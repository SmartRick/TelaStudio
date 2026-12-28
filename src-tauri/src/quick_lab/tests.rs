use serde_json::json;

use super::video::apply_quick_video_preset_options;
use super::*;
use crate::tela::compiler::snap_minimax_frames;
use crate::tela::doctor::ModelInventory;

fn mock_inv() -> ModelInventory {
    ModelInventory {
        diffusion_models: vec![
            "minimax_h3_fl2va_pruned_int8_convrot.safetensors".into(),
            "minimax_h3_ref2va_pruned_int8_convrot.safetensors".into(),
            "fasth3_omniref_8step_pruned_int8_convrot.safetensors".into(),
        ],
        text_encoders: vec!["qwen3vl_32b_minimax_h3_int8_convrot.safetensors".into()],
        vaes: vec![
            "minimax_h3_video_vae_int8_convrot.safetensors".into(),
            "minimax_h3_audio_vae_fp32.safetensors".into(),
        ],
        loras: vec![
            "minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors".into(),
            "pika_h3_flex_ref2va_v1_bf16.safetensors".into(),
            "anyflow2_h3_ref2va_33b_4step_bf16.safetensors".into(),
            "anyflow2_h3_t2va_33b_4step_bf16.safetensors".into(),
            "pi_h3_1_5_4step_dwd_adapter_int8_convrot.safetensors".into(),
            "pi_h3_1_5_2step_dwd_adapter_int8_convrot.safetensors".into(),
        ],
        upscalers: vec![
            "relayvsr_x2.safetensors".into(),
            "minimax_h3_latent_upscaler_3d_v1_bf16.safetensors".into(),
        ],
        model_patches: vec![],
        refmods: vec![],
        has_ref2va: true,
        has_fl2va: true,
        has_h3_image: false,
        has_ideogram: false,
        has_viggle_remake: false,
        has_viggle_remake_swap: false,
        has_viggle_remake_edit: false,
        has_fasth3: true,
        has_controlnet: false,
        has_pih3: true,
        has_pih3_4step: true,
        has_pih3_2step: true,
        has_anyflow2: true,
        has_codecopsd: true,
        has_latent_upscaler_3d: true,
        has_taomate_refvsr: true,
        has_video_vae_fp16: false,
        has_text_encoder: true,
        has_video_vae: true,
        has_audio_vae: true,
        has_image_vae: false,
        has_preview_tae: false,
        has_relayvsr: true,
        has_relayvsr_x4: false,
        has_seedvr2: false,
        has_seedvr2_3b: false,
        has_seedvr2_7b: false,
        default_ref2va: Some("minimax_h3_ref2va_pruned_int8_convrot.safetensors".into()),
        default_fl2va: Some("minimax_h3_fl2va_pruned_int8_convrot.safetensors".into()),
        default_fasth3: Some("fasth3_omniref_8step_pruned_int8_convrot.safetensors".into()),
        default_viggle_swap: None,
        default_viggle_edit: None,
        default_controlnet: None,
        default_h3_image: None,
        default_ideogram: None,
        default_ref2va_turbo: Some("pika_h3_flex_ref2va_v1_bf16.safetensors".into()),
        default_fl2va_turbo: Some(
            "minimax_h3_fl2v_turbo_8step_v1.0_comfyui_bf16.safetensors".into(),
        ),
        default_anyflow2_ref2va: Some("anyflow2_h3_ref2va_33b_4step_bf16.safetensors".into()),
        default_anyflow2_t2va: Some("anyflow2_h3_t2va_33b_4step_bf16.safetensors".into()),
        default_pih3_4step: Some("pi_h3_1_5_4step_dwd_adapter_int8_convrot.safetensors".into()),
        default_pih3_2step: Some("pi_h3_1_5_2step_dwd_adapter_int8_convrot.safetensors".into()),
        default_codecopsd: Some("codecopsd_minimax_h3_ref2va.safetensors".into()),
        default_latent_upscaler_3d: Some(
            "minimax_h3_latent_upscaler_3d_v1_bf16.safetensors".into(),
        ),
        default_taomate_adapter: Some("taomate_refvsr_adapter.safetensors".into()),
        default_taomate_upsampler: Some("taomate_refvsr_upsampler.safetensors".into()),
        video_ready: true,
        missing_for_video: vec![],
    }
}

#[test]
fn test_quick_video_short_keeps_standard_cfg() {
    let inv = mock_inv();
    let mut body = json!({});
    let up = apply_quick_video_preset_options(
        body.as_object_mut().unwrap(),
        "standard",
        "auto",
        false,
        false,
        snap_minimax_frames(15.0, 24),
        false,
        false,
        false,
        false,
        false,
        &inv,
    )
    .unwrap();
    assert!(up.is_none());
    assert_eq!(body["cfg"], json!(3.5));
    assert_eq!(body["steps"], json!(22));
    assert!(body.get("prompt_neg").is_some());
    let opts: Vec<String> = serde_json::from_value(body["options"].clone()).unwrap();
    assert!(!opts.iter().any(|o| o.starts_with("window-frames=")));
    assert!(opts.iter().any(|o| o.starts_with("guidance=zero-star")));
    assert!(opts.iter().any(|o| o == "shift=12/3"));
}

#[test]
fn test_quick_video_long_30s_master_vsr_enables_windowing_and_keeps_upscaler() {
    let inv = mock_inv();
    let mut body = json!({});
    let frames = snap_minimax_frames(30.0, 24);
    assert_eq!(frames, 736);
    let up = apply_quick_video_preset_options(
        body.as_object_mut().unwrap(),
        "master_vsr",
        "auto",
        false,
        true,
        frames,
        false,
        false,
        false,
        true,
        true,
        &inv,
    )
    .unwrap();
    assert_eq!(up.as_deref(), Some("relayvsr"));
    assert_eq!(body["cfg"], json!(1.0));
    assert_eq!(body["steps"], json!(8));
    assert_eq!(body["sampler"], json!("euler"));
    assert!(body.get("prompt_neg").is_none());
    let opts: Vec<String> = serde_json::from_value(body["options"].clone()).unwrap();
    assert!(opts.iter().any(|o| o == "window-frames=124"));
    assert!(opts.iter().any(|o| o == "window-overlap=22"));
    assert!(opts.iter().any(|o| o == "keyframe-until=0"));
    assert!(opts.iter().any(|o| o == "upscaler=relayvsr"));
    assert!(!opts.iter().any(|o| o == "ref-tokens=codec"));
    assert!(!opts.iter().any(|o| o.starts_with("spectral=")));
    assert!(!opts.iter().any(|o| o.starts_with("step-cache=")));
}

#[test]
fn test_quick_video_anyflow2_pih3_and_latent_upscale() {
    let inv = mock_inv();
    let mut b1 = json!({});
    apply_quick_video_preset_options(
        b1.as_object_mut().unwrap(),
        "turbo_draft",
        "anyflow2",
        true,
        false,
        124,
        false,
        false,
        false,
        false,
        false,
        &inv,
    )
    .unwrap();
    assert_eq!(b1["steps"], json!(4));
    assert_eq!(b1["sampler"], json!("euler"));
    let o1: Vec<String> = serde_json::from_value(b1["options"].clone()).unwrap();
    assert!(o1.iter().any(|o| o == "shift=12/3"));
    assert!(o1.iter().any(|o| o.contains("anyflow2_h3_t2va")));
    assert!(o1
        .iter()
        .any(|o| o.starts_with("latent-upscaler=minimax_h3_latent_upscaler_3d")));

    let mut b2 = json!({});
    apply_quick_video_preset_options(
        b2.as_object_mut().unwrap(),
        "turbo_draft",
        "pih3_2step",
        false,
        true,
        124,
        true,
        false,
        false,
        false,
        true,
        &inv,
    )
    .unwrap();
    assert_eq!(b2["steps"], json!(2));
    let o2: Vec<String> = serde_json::from_value(b2["options"].clone()).unwrap();
    assert!(o2.iter().any(|o| o.starts_with("dwd-adapter=pi_h3_1_5_2step")));
    assert!(o2.iter().any(|o| o == "lora=none"));
    assert!(!o2.iter().any(|o| o == "ref-tokens=codec"));

    let mut b2c = json!({});
    apply_quick_video_preset_options(
        b2c.as_object_mut().unwrap(),
        "turbo_draft",
        "auto",
        false,
        true,
        124,
        true,
        false,
        false,
        false,
        true,
        &inv,
    )
    .unwrap();
    let o2c: Vec<String> = serde_json::from_value(b2c["options"].clone()).unwrap();
    assert!(o2c.iter().any(|o| o == "ref-tokens=codec"));
    assert!(o2c
        .iter()
        .any(|o| o.contains("codecopsd_minimax_h3_ref2va.safetensors:1.00:ref")));

    let mut b3 = json!({});
    apply_quick_video_preset_options(
        b3.as_object_mut().unwrap(),
        "turbo_draft",
        "pih3_2step",
        false,
        false,
        736,
        true,
        false,
        false,
        false,
        false,
        &inv,
    )
    .unwrap();
    let o3: Vec<String> = serde_json::from_value(b3["options"].clone()).unwrap();
    assert!(!o3.iter().any(|o| o.starts_with("dwd-adapter=")));
    assert!(o3.iter().any(|o| o == "window-frames=124"));
}

#[test]
fn test_build_upscaler_spec_respects_tela_engine_whitelists() {
    let (spec_rv_img, label_rv_img) = build_upscaler_spec(
        "relayvsr",
        true,
        &QuickUpscaleOptions {
            detail: Some(0.75),
            interval: Some(8),
            color_fix: Some("lab".into()),
            tile: Some(512),
            seed: Some(42),
            ..Default::default()
        },
    );
    assert_eq!(spec_rv_img, "relayvsr:detail=0.75:seed=42");
    assert_eq!(label_rv_img, "2x");

    let (spec_rv_vid, label_rv_vid) = build_upscaler_spec(
        "relayvsr-x4",
        false,
        &QuickUpscaleOptions {
            detail: Some(0.6),
            interval: Some(8),
            ..Default::default()
        },
    );
    assert_eq!(spec_rv_vid, "relayvsr-x4:detail=0.60:interval=8");
    assert_eq!(label_rv_vid, "4x");

    let (spec_s_img, label_s_img) = build_upscaler_spec(
        "seedvr2-7b",
        true,
        &QuickUpscaleOptions {
            scale: Some(3.0),
            color_fix: Some("wavelet".into()),
            noise: Some(0.06),
            tile: Some(512),
            tile_overlap: Some(64),
            batch: Some(9),
            overlap: Some(2),
            seed: Some(123),
            ..Default::default()
        },
    );
    assert_eq!(
        spec_s_img,
        "seedvr2-7b:x3:color-fix=wavelet:noise=0.06:tile=512:tile-overlap=64:seed=123"
    );
    assert_eq!(label_s_img, "3x");

    let (spec_s_vid, label_s_vid) = build_upscaler_spec(
        "seedvr2",
        false,
        &QuickUpscaleOptions {
            scale: Some(1.5),
            color_fix: Some("lab".into()),
            batch: Some(10),
            overlap: Some(1),
            ..Default::default()
        },
    );
    assert_eq!(spec_s_vid, "seedvr2:x1.5:color-fix=lab:batch=9:overlap=1");
    assert_eq!(label_s_vid, "1.5x");
}
