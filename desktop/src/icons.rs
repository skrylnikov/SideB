use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};
use std::borrow::Cow;

// GPUI's default bundle only includes the icons used by its own controls.
icon_assets!(
    SideBIcons,
    [
        ArrowLeft,
        AudioLines,
        Check,
        ChevronRight,
        Disc3,
        Download,
        Heart,
        LayoutGrid,
        List,
        ArrowDownWideNarrow,
        ListMusic,
        ListPlus,
        Loader,
        Maximize2,
        Minimize2,
        Mic,
        Music,
        Pause,
        Play,
        Radio,
        RefreshCw,
        Repeat,
        Repeat1,
        Shuffle,
        SkipBack,
        SkipForward,
        Settings,
        Activity,
        Library,
        House,
        ChartColumn,
        ListChecks,
        Search,
        Trash,
        Volume1,
        Volume2,
        VolumeX,
        X
    ]
);
pub struct AppAssets;
impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match SideBIcons.load(path)? {
            Some(svg) => Ok(Some(svg)),
            None => Assets.load(path),
        }
    }
    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut files = Assets.list(path)?;
        files.extend(SideBIcons.list(path)?);
        files.sort();
        files.dedup();
        Ok(files)
    }
}
#[test]
fn every_control_has_an_svg() {
    use gpui_kit::assets::IconName;
    for src in [
        include_str!("deck.rs"),
        include_str!("browser.rs"),
        include_str!("listening.rs"),
    ] {
        for usage in src.split("Glyph::").skip(1) {
            let name = usage.split(|c: char| !c.is_alphanumeric()).next().unwrap();
            let glyph = IconName::ALL
                .iter()
                .find(|g| format!("{g:?}") == name)
                .unwrap();
            assert!(
                AppAssets
                    .load(&glyph.path())
                    .unwrap()
                    .is_some_and(|bytes| !bytes.is_empty()),
                "{name}"
            );
        }
    }
}
