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

#[test]
fn test_all_mcp_specs_schema_consistency_and_uniqueness() {
    use std::collections::HashSet;

    let specs = all_tool_specs();
    assert!(specs.len() >= 44, "expected >= 44 MCP tools, got {}", specs.len());
    let mut names = HashSet::new();
    for spec in &specs {
        assert!(
            names.insert(spec.name),
            "duplicate MCP tool name: {}",
            spec.name
        );
        let schema = &spec.input_schema;
        assert_eq!(
            schema.get("type").and_then(|v| v.as_str()),
            Some("object"),
            "tool {} inputSchema must be object",
            spec.name
        );
        let props = schema
            .get("properties")
            .and_then(|v| v.as_object())
            .unwrap_or_else(|| panic!("tool {} missing properties object", spec.name));
        if let Some(req) = schema.get("required").and_then(|v| v.as_array()) {
            for r in req {
                let key = r.as_str().expect("required item must be string");
                assert!(
                    props.contains_key(key),
                    "tool {} required field '{}' missing from properties",
                    spec.name,
                    key
                );
            }
        }
    }
    // 抽检关键新增工具与对齐字段
    let quick_img = specs.iter().find(|s| s.name == "tela_quick_run_image").unwrap();
    assert!(
        quick_img.input_schema.get("required").is_none(),
        "tela_quick_run_image prompt should be optional for mode=refine"
    );
    let arrange = specs.iter().find(|s| s.name == "tela_director_arrange_shots").unwrap();
    let shot_props = arrange.input_schema["properties"]["shot"]["properties"]
        .as_object()
        .unwrap();
    assert!(shot_props.contains_key("refs"));
    assert!(shot_props.contains_key("refVideos"));
    assert!(shot_props.contains_key("refAudios"));
    assert!(names.contains("tela_director_export_pack"));
    assert!(names.contains("tela_director_import_pack"));
    assert!(names.contains("tela_history_clear_failed"));
}
