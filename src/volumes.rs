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
pub(super) struct Volumes(Option<Vec<Volume>>);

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
            let volumes = cx.background_executor().spawn(async { mounted() }).await;
            let set = cx.update(|cx| {
                if get(cx) != volumes {
                    cx.set_global(Volumes(Some(volumes)));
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
