//! Mounted volumes. macOS says when one comes or goes, so nothing looks for them
//! again and again. This never reads a volume, which could ask for permission.
use block2::RcBlock;
use gpui::{App, Global};
use objc2::{rc::autoreleasepool, MainThreadMarker};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidMountNotification, NSWorkspaceDidRenameVolumeNotification,
    NSWorkspaceDidUnmountNotification,
};
use objc2_foundation::{NSFileManager, NSNotification, NSString, NSVolumeEnumerationOptions};
use std::{
    path::{Path, PathBuf},
    ptr::NonNull,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Volume {
    pub(super) name: String,
    pub(super) path: PathBuf,
}

/// The volumes at this moment. None until macOS has answered once.
#[derive(Default)]
pub(super) struct Volumes(Option<Vec<Volume>>, Vec<PathBuf>);

impl Global for Volumes {}

fn mounted() -> Vec<Volume> {
    autoreleasepool(|_| {
        let manager = NSFileManager::defaultManager();
        let urls = manager.mountedVolumeURLsIncludingResourceValuesForKeys_options(
            None,
            NSVolumeEnumerationOptions::SkipHiddenVolumes,
        );
        let paths = urls.iter().flat_map(|urls| urls.iter());
        let paths = paths.filter_map(|url| url.to_file_path());
        let volumes = paths.map(|path| {
            let name = match path.file_name() {
                Some(name) => super::display(name),
                // Only the startup volume has a name that its path lacks.
                None => manager
                    .displayNameAtPath(&NSString::from_str("/"))
                    .to_string(),
            };
            Volume { name, path }
        });
        volumes.collect()
    })
}

/// Where network volumes are mounted. This asks the kernel for what it already
/// knows, so a server that does not answer cannot hold it up.
fn network_mounts() -> Vec<PathBuf> {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};
    let mut list: *mut libc::statfs = std::ptr::null_mut();
    // SAFETY: The call stores a new array in `list` and returns its length. It is
    // read once and freed here.
    unsafe {
        let count = getmntinfo_r_np(&mut list, libc::MNT_NOWAIT);
        if count <= 0 || list.is_null() {
            return Vec::new();
        }
        let mounts = std::slice::from_raw_parts(list, count as usize).iter();
        let remote = mounts.filter(|mount| mount.f_flags & libc::MNT_LOCAL as u32 == 0);
        let paths = remote.map(|mount| {
            let path = CStr::from_ptr(mount.f_mntonname.as_ptr());
            Path::new(std::ffi::OsStr::from_bytes(path.to_bytes())).to_owned()
        });
        let paths = paths.collect();
        libc::free(list.cast());
        paths
    }
}

extern "C" {
    // Intel Macs have an older function under the plain name.
    #[cfg_attr(target_arch = "x86_64", link_name = "getmntinfo_r_np$INODE64")]
    fn getmntinfo_r_np(list: *mut *mut libc::statfs, flags: libc::c_int) -> libc::c_int;
}

/// Whether this path is on a network volume, where reading can take long.
pub(super) fn remote(path: &Path, cx: &App) -> bool {
    let volumes = cx.try_global::<Volumes>();
    volumes.is_some_and(|volumes| volumes.1.iter().any(|mount| path.starts_with(mount)))
}

pub(super) fn get(cx: &App) -> &[Volume] {
    let volumes = cx.try_global::<Volumes>();
    volumes
        .and_then(|volumes| volumes.0.as_deref())
        .unwrap_or(&[])
}

/// Whether this path is on a volume that is not mounted.
fn is_offline(path: &Path, volumes: Option<&[Volume]>) -> bool {
    let Some(volumes) = volumes else {
        return false;
    };
    let Ok(inside) = path.strip_prefix("/Volumes") else {
        return false;
    };
    let Some(name) = inside.iter().next() else {
        return false;
    };
    let root = Path::new("/Volumes").join(name);
    !volumes.iter().any(|volume| volume.path == root)
}

pub(super) fn offline(path: &Path, cx: &App) -> bool {
    let volumes = cx.try_global::<Volumes>();
    is_offline(path, volumes.and_then(|volumes| volumes.0.as_deref()))
}

/// Keep the list up to date for as long as Ferrum runs.
pub(super) fn watch(cx: &mut App) {
    if MainThreadMarker::new().is_none() {
        return;
    }
    let (send, changed) = async_channel::bounded(1);
    let _ = send.try_send(());
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: These are constant names of AppKit.
    let names = unsafe {
        [
            NSWorkspaceDidMountNotification,
            NSWorkspaceDidUnmountNotification,
            NSWorkspaceDidRenameVolumeNotification,
        ]
    };
    for name in names {
        let send = send.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            let _ = send.try_send(());
        });
        // SAFETY: Without a queue the block runs where AppKit posts, which is the
        // main thread. The channel it holds could go to any thread anyway.
        let observer = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        // It observes until Ferrum quits.
        std::mem::forget(observer);
    }
    cx.spawn(async move |cx| {
        while changed.recv().await.is_ok() {
            // A network volume that hangs must not hold up the window.
            let (volumes, remote) = cx
                .background_executor()
                .spawn(async { (mounted(), network_mounts()) })
                .await;
            let set = cx.update(|cx| {
                let known = cx.try_global::<Volumes>();
                if known.is_none_or(|known| known.1 != remote) || get(cx) != volumes {
                    cx.set_global(Volumes(Some(volumes), remote));
                }
            });
            if set.is_err() {
                break;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_startup_volume_is_there_and_has_a_name() {
        let volumes = mounted();
        let startup = volumes.iter().find(|volume| volume.path == Path::new("/"));
        assert!(startup.is_some_and(|volume| volume.name.len() > 1 && volume.name != "/"));
        // Parts of the system are volumes too, but nobody wants to see them.
        assert!(!volumes.iter().any(|v| v.path.starts_with("/System")));
    }

    #[test]
    fn the_startup_volume_is_not_on_the_network() {
        let mounts = network_mounts();
        assert!(!mounts.contains(&"/".into()), "{mounts:?}");
        assert!(mounts.iter().all(|mount| mount.is_absolute()));
    }

    #[test]
    fn only_paths_on_missing_volumes_are_offline() {
        let volumes = [Volume {
            name: "Disk".into(),
            path: "/Volumes/Disk".into(),
        }];
        let offline = |path: &str| is_offline(Path::new(path), Some(&volumes));
        assert!(!offline("/Volumes/Disk") && !offline("/Volumes/Disk/a/b"));
        assert!(offline("/Volumes/Disk 2") && offline("/Volumes/Gone/a"));
        assert!(!offline("/Users/me") && !offline("/Volumes") && !offline("/"));
        // Before macOS has answered, nothing is called offline.
        assert!(!is_offline(Path::new("/Volumes/Gone"), None));
    }
}
