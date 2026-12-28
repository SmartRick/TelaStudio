use super::*;
use crate::project::types::{DirectorAsset, DirectorSharedAssets};


#[test]
fn test_normalize_alias_mentions_prefers_longest_and_skips_email() {
    let shared = DirectorSharedAssets {
        common_enabled: true,
        common_prompt: String::new(),
        images: vec![
            DirectorAsset {
                id: "a1".into(),
                kind: "image".into(),
                slot_index: 0,
                alias: "小猫".into(),
                rel_path: "projects/p/assets/cat.png".into(),
                original_name: None,
                thumb_rel_path: None,
            },
            DirectorAsset {
                id: "a2".into(),
                kind: "image".into(),
                slot_index: 2,
                alias: "小猫侦探".into(),
                rel_path: "projects/p/assets/detective.png".into(),
                original_name: None,
                thumb_rel_path: None,
            },
        ],
        videos: vec![],
        audios: vec![],
    };

    let out = normalize_prompt_alias_mentions(
        "@小猫侦探 和 @小猫 一起查看 test@小猫.com 与 @图1",
        &shared,
        None,
    );
    assert_eq!(out, "<Picture 3> 和 <Picture 1> 一起查看 test@小猫.com 与 <Picture 1>");
}
