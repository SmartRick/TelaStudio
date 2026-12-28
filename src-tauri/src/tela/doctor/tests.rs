
use super::*;

fn empty_inv() -> ModelInventory {
    ModelInventory {
        diffusion_models: vec![],
        text_encoders: vec![],
        vaes: vec![],
        loras: vec![],
        upscalers: vec![],
        model_patches: vec![],
        refmods: vec![],
        has_ref2va: false,
        has_fl2va: false,
        has_h3_image: false,
        has_ideogram: false,
        has_viggle_remake: false,
        has_viggle_remake_swap: false,
        has_viggle_remake_edit: false,
        has_fasth3: false,
        has_controlnet: false,
        has_pih3: false,
        has_pih3_4step: false,
        has_pih3_2step: false,
        has_anyflow2: false,
        has_codecopsd: false,
        has_latent_upscaler_3d: false,
        has_taomate_refvsr: false,
        has_video_vae_fp16: false,
        has_text_encoder: false,
        has_video_vae: false,
        has_audio_vae: false,
        has_image_vae: false,
        has_preview_tae: false,
        has_relayvsr: false,
        has_relayvsr_x4: false,
        has_seedvr2: false,
        has_seedvr2_3b: false,
        has_seedvr2_7b: false,
        default_ref2va: None,
        default_fl2va: None,
        default_fasth3: None,
        default_viggle_swap: None,
        default_viggle_edit: None,
        default_controlnet: None,
        default_h3_image: None,
        default_ideogram: None,
        default_ref2va_turbo: None,
        default_fl2va_turbo: None,
        default_anyflow2_ref2va: None,
        default_anyflow2_t2va: None,
        default_pih3_4step: None,
        default_pih3_2step: None,
        default_codecopsd: None,
        default_latent_upscaler_3d: None,
        default_taomate_adapter: None,
        default_taomate_upsampler: None,
        video_ready: false,
        missing_for_video: vec![],
    }
}

#[test]
fn test_validate_upscaler_ready_rejects_missing_seedvr2_and_accepts_relayvsr() {
    let mut inv = empty_inv();
    inv.upscalers = vec!["relayvsr_x2_lightx2v_int8_convrot.safetensors".into()];
    inv.vaes = vec!["relayvsr_flash_vae_x2_fp32.safetensors".into()];
    inv.has_relayvsr = true;
    inv.has_seedvr2 = false;

    assert_eq!(validate_upscaler_ready(&inv, "relayvsr").unwrap(), "relayvsr");
    assert_eq!(validate_upscaler_ready(&inv, "").unwrap(), "relayvsr");
    let err = validate_upscaler_ready(&inv, "seedvr2").unwrap_err().to_string();
    assert!(err.contains("SeedVR2"));
    assert!(err.contains("RelayVSR 2x"));

    // TaoMate-RefVSR requires adapter + upsampler + video model
    assert!(validate_upscaler_ready(&inv, "taomate_refvsr").is_err());
    inv.has_taomate_refvsr = true;
    assert_eq!(
        validate_upscaler_ready(&inv, "taomate_refvsr").unwrap(),
        "taomate_refvsr"
    );
}

#[test]
fn test_validate_upscaler_ready_rejects_fp8_seedvr2() {
    let mut inv = empty_inv();
    inv.upscalers = vec!["seedvr2_ema_3b_fp8_e4m3fn.safetensors".into()];
    inv.vaes = vec!["seedvr2_ema_vae_fp16.safetensors".into()];
    inv.has_seedvr2 = true; // even if flag were true, matching dit rejects fp8
    let err = validate_upscaler_ready(&inv, "seedvr2").unwrap_err().to_string();
    assert!(err.contains("SeedVR2"));
}

#[test]
fn test_pick_best_image_model_prefers_dedicated_then_ref2va() {
    let mut inv = empty_inv();
    inv.default_ref2va = Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors".into());
    assert_eq!(
        pick_best_image_model(&inv, true).as_deref(),
        Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors")
    );

    inv.diffusion_models
        .push("minimax_h3_image_pruned_int8_convrot.safetensors".into());
    assert_eq!(
        pick_best_image_model(&inv, false).as_deref(),
        Some("minimax_h3_image_pruned_int8_convrot.safetensors")
    );

    inv.diffusion_models
        .push("ideogram_4.6_int8_convrot.safetensors".into());
    assert_eq!(
        pick_best_image_model(&inv, true).as_deref(),
        Some("ideogram_4.6_int8_convrot.safetensors")
    );
}

#[test]
fn test_compute_recommendation_allows_same_cuda_major_minor_compat() {
    // CUDA 13.3 宿主机驱动 + CUDA 13.4 运行时，kernel_image_ok = true 时不应误报驱动偏低
    let rec = compute_recommendation(
        "RTX 4090",
        89,
        true,
        true,
        "",
        13030,
        13040,
        24109,
        49152,
        true,
    );
    assert!(rec.warnings.is_empty(), "unexpected warnings: {:?}", rec.warnings);

    // 跨大版本（CUDA 12.x 驱动运行 CUDA 13.4）必须给出警告
    let old_major = compute_recommendation(
        "RTX 4090",
        89,
        true,
        true,
        "",
        12080,
        13040,
        24109,
        49152,
        true,
    );
    assert!(old_major.warnings.iter().any(|w| w.contains("驱动版本偏低")));

    // 同大版本但内核校验未通过时仍应警告
    let bad_kernel = compute_recommendation(
        "RTX 4090",
        89,
        true,
        false,
        "ptx mismatch",
        13030,
        13040,
        24109,
        49152,
        true,
    );
    assert!(bad_kernel.warnings.iter().any(|w| w.contains("驱动版本偏低")));
}
