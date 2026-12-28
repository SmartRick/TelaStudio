use super::downloader::build_candidate_urls;
use super::*;
use crate::paths::{AppConfig, AppPaths};
use std::collections::HashSet;

#[test]
fn test_model_packs_catalog_integrity() {
    let tmp = std::env::temp_dir().join("tela_studio_catalog_test");
    let _ = std::fs::create_dir_all(&tmp);
    let paths = AppPaths {
        portable: false,
        root_dir: tmp.clone(),
        models_dir: tmp.join("models"),
        projects_dir: tmp.join("projects"),
        outputs_dir: tmp.join("outputs"),
        data_dir: tmp.join("data"),
        cache_dir: tmp.join("cache"),
        spill_dir: tmp.join("spill"),
        live_preview_dir: tmp.join("live"),
        logs_dir: tmp.join("logs"),
        config_path: tmp.join("config.json"),
        tela_runtime_dir: tmp.join("runtime"),
        tela_bin: tmp.join("tela.exe"),
        ffmpeg_bin: tmp.join("ffmpeg.exe"),
        ffprobe_bin: tmp.join("ffprobe.exe"),
    };
    let cfg = AppConfig::default();
    let packs = build_model_packs(&paths, &cfg, "video_core_int8");

    assert!(packs.len() >= 18, "expected full TELA catalog, got {}", packs.len());

    let allowed_cats: HashSet<&str> = ["core", "image", "turbo", "upscale", "editing"]
        .into_iter()
        .collect();
    let mut pack_ids = HashSet::new();

    for p in &packs {
        assert!(pack_ids.insert(p.id.clone()), "duplicate pack id: {}", p.id);
        assert!(allowed_cats.contains(p.category.as_str()), "unexpected category: {}", p.category);
        assert!(!p.files.is_empty(), "empty pack: {}", p.id);
        assert!(p.total_bytes > 0, "zero total bytes: {}", p.id);

        let mut file_ids = HashSet::new();
        for f in &p.files {
            assert!(file_ids.insert(f.id.clone()), "duplicate file id {} in {}", f.id, p.id);
            assert!(!f.dest_rel.starts_with('/') && !f.dest_rel.contains(".."));
            assert!(f.dest_rel.ends_with(".safetensors"));
            assert!(f.bytes > 0);
            assert!(!f.hf_repo.is_empty() && !f.hf_path.is_empty());
            assert_ne!(f.hf_repo, "sfumato-ai/RelayVSR", "broken legacy repo must stay removed");
            if let Some(sha) = &f.sha256 {
                assert_eq!(sha.len(), 64, "invalid sha256 length for {}", f.id);
            }
            let urls = build_candidate_urls(f, "modelscope");
            assert!(!urls.is_empty());
        }
    }

    // Verify all key newly added ecosystems exist
    for expected_id in [
        "video_core_int4",
        "video_core_int8",
        "video_fl2va_int8",
        "video_fl2va_int4",
        "video_fasth3_omni",
        "video_core_nvfp4",
        "image_ideogram_int8",
        "image_h3_16mp_int8",
        "image_h3_16mp_int4",
        "image_workshop_ostris",
        "turbo_loras",
        "turbo_anyflow2",
        "turbo_pih3_dwd",
        "turbo_codecopsd",
        "upscale_relayvsr",
        "upscale_relayvsr_x4",
        "upscale_seedvr2_3b",
        "upscale_seedvr2_7b",
        "upscale_latent_2k",
        "edit_viggle_remake_int8",
        "edit_viggle_remake_int4",
        "edit_controlnet_union",
        "edit_video_vae_fp16",
    ] {
        assert!(pack_ids.contains(expected_id), "missing expected pack {expected_id}");
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn test_compute_models_storage_counts_files_and_symlinks() {
    let tmp = std::env::temp_dir().join(format!(
        "tela_storage_test_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    let models_dir = tmp.join("models");
    let target_dir = tmp.join("dedup_pool");
    std::fs::create_dir_all(models_dir.join("vae")).unwrap();
    std::fs::create_dir_all(&target_dir).unwrap();

    let real_a = models_dir.join("vae").join("a.safetensors");
    std::fs::write(&real_a, vec![0u8; 4096]).unwrap();

    let pooled = target_dir.join("pooled_blob");
    std::fs::write(&pooled, vec![1u8; 8192]).unwrap();

    let mut expected_bytes = 4096u64;
    let mut expected_count = 1usize;

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&pooled, models_dir.join("vae").join("b.safetensors"))
            .unwrap();
        expected_bytes += 8192;
        expected_count += 1;
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_file(
            &pooled,
            models_dir.join("vae").join("b.safetensors"),
        )
        .is_ok()
        {
            expected_bytes += 8192;
            expected_count += 1;
        }
    }

    let paths = AppPaths {
        portable: true,
        root_dir: tmp.clone(),
        models_dir,
        projects_dir: tmp.join("projects"),
        outputs_dir: tmp.join("outputs"),
        data_dir: tmp.join("data"),
        cache_dir: tmp.join("cache"),
        spill_dir: tmp.join("spill"),
        live_preview_dir: tmp.join("live"),
        logs_dir: tmp.join("logs"),
        config_path: tmp.join("config.json"),
        tela_runtime_dir: tmp.join("runtime"),
        tela_bin: tmp.join("tela"),
        ffmpeg_bin: tmp.join("ffmpeg"),
        ffprobe_bin: tmp.join("ffprobe"),
    };
    let summary = compute_models_storage(&paths, &AppConfig::default());
    assert_eq!(summary.local_bytes, expected_bytes);
    assert_eq!(summary.local_file_count, expected_count);
    let _ = std::fs::remove_dir_all(&tmp);
}
