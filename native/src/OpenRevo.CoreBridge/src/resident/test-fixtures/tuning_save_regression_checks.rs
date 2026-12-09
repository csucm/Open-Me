//! Bounded Issue D regression checks entering real TuningEditor::save and
//! HardwareSession::tuning_editor_command (action=6) on isolated Windows temp
//! roots under .build/rc-113-fixed-preview-root-cause-20261206/fixtures-d.
//! Uses pre-filled pure TuningSnapshot only; zero Read/Apply/hardware/product calls.

use super::super::*;
use super::state;
use std::process::Command;

fn fixture_root(case_name: &str) -> PathBuf {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("project root");
    let base = project
        .join(".build")
        .join("rc-113-fixed-preview-root-cause-20261206")
        .join("fixtures-d");
    fs::create_dir_all(&base).expect("create isolated fixtures-d base");
    let dir = base.join(case_name);
    assert!(
        !dir.exists(),
        "fixture case directory must be fresh (CreateNew), already exists: {}",
        dir.display()
    );
    fs::create_dir(&dir).expect("CreateNew isolated fixture case dir");
    dir
}

fn load_pure_snapshot_and_profile() -> (TuningSnapshot, TuningProfile, String) {
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("project root");
    let source_path = project.join("native/contracts/tuning-profile/v2/cases.json");
    let source: Value = serde_json::from_slice(&fs::read(&source_path).unwrap()).unwrap();
    let snap = state(&source["StateSubstitute"]);
    let profile: TuningProfile = serde_json::from_value(source["BaseProfile"].clone()).unwrap();
    let baseline = source["Baseline"].as_str().unwrap().to_owned();
    (snap, profile, baseline)
}

fn make_preset(id: &str, title: &str, profile: TuningProfile) -> Preset {
    Preset {
        id: id.to_owned(),
        name: title.to_owned(),
        icon: "star".to_owned(),
        built_in: BUILTINS.contains(&id),
        profile,
        adjustments: Vec::new(),
    }
}

fn count_tmp_files(dir: &Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .count()
}

/// Exact sealed 96564181 baseline save sequence (before prepare_profiles_directory fix)
/// calling real validate_directory and real config_io::atomic_write_with_retry.
fn sealed_96564181_baseline_save(root: &Path, p: &Preset, state: &TuningSnapshot) -> Result<(), String> {
    state.validate(&p.profile, true)?;
    name(&p.name)?;
    let path = profile_file(root, &p.id)?;
    validate_directory(path.parent().ok_or("无效预设目录")?)?;
    config_io::atomic_write_with_retry(
        &path,
        &serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?,
    )
}

#[test]
fn d_red_baseline_empty_root_missing_profiles_produces_real_win32_error_3() {
    let root = fixture_root("red_empty_root");
    assert!(!root.join("profiles").exists());
    let (snap, profile, _) = load_pure_snapshot_and_profile();
    let preset = make_preset("user_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "红基线方案", profile);

    let err = sealed_96564181_baseline_save(&root, &preset, &snap)
        .expect_err("sealed 96564181 baseline must fail when profiles dir is missing");
    println!(
        "TRACE:{{\"case\":\"d_red_baseline_missing_profiles\",\"error\":{}}}",
        json!(err)
    );
    assert!(
        err.contains("Cannot create temporary file"),
        "expected real config_io temporary file error, got: {err}"
    );
    assert!(
        err.contains("os error 3"),
        "expected real Win32 ERROR_PATH_NOT_FOUND (os error 3), got: {err}"
    );
    assert!(!root.join("profiles").exists());
}

#[test]
fn d_green_empty_root_first_write_safe_json_readback_and_action6() {
    let (snap, profile, baseline) = load_pure_snapshot_and_profile();

    // Part A: Direct real TuningEditor::save on truly empty root (profiles absent).
    let root_save = fixture_root("green_empty_save");
    assert!(!root_save.join("profiles").exists());
    let editor = TuningEditor::new(root_save.clone());
    let preset = make_preset("user_11111111111111111111111111111111", "首次保存", profile.clone());
    editor
        .save(&preset, &snap)
        .expect("fixed TuningEditor::save must succeed on empty root");

    let profiles_dir = root_save.join("profiles");
    let dir_meta = fs::symlink_metadata(&profiles_dir).unwrap();
    assert!(dir_meta.is_dir() && dir_meta.file_attributes() & 0x400 == 0);
    let saved_path = profiles_dir.join("user_11111111111111111111111111111111.json");
    assert!(saved_path.is_file());
    assert_eq!(count_tmp_files(&profiles_dir), 0);

    let raw = bytes(&saved_path)
        .expect("safe bytes() readback")
        .expect("saved preset file exists");
    let parsed: Preset = parse(&raw).expect("safe parse() JSON readback");
    assert_eq!(parsed.id, preset.id);
    assert_eq!(parsed.name, preset.name);
    assert_eq!(json!(parsed.profile), json!(preset.profile));
    assert_eq!(parsed.built_in, false);

    // Part B: Real HardwareSession::tuning_editor_command action=6 (SavePreset New)
    // with pre-filled pure TuningSnapshot only (ZERO Read/Apply/hardware calls).
    let root_cmd = fixture_root("green_empty_action6");
    assert!(!root_cmd.join("profiles").exists());
    let mut owner = HardwareSession::new(root_cmd.clone(), false);
    owner.delegated_active = true;
    owner.admission = json!({"ready": true, "capabilities": {"custom_tuning": true}});

    let mut editor_cmd = TuningEditor::new(root_cmd.clone());
    editor_cmd.baseline = Some(baseline.clone());
    editor_cmd.classic = Some(snap.clone());
    editor_cmd.current = Some(profile.clone());

    let req_json = json!({
        "Action": 6,
        "Baseline": baseline,
        "Name": "空根动作六",
        "Profile": profile
    });
    let dto: contract::PanelTuningRequest = serde_json::from_value(req_json).unwrap();
    let cmd = tuning_command(&dto).expect("valid action=6 SavePreset command");
    let mut prefs = json!({});

    let receipt = owner.tuning_editor_command(&mut editor_cmd, &cmd, None, &mut prefs);
    assert!(
        matches!(receipt.outcome, Outcome::ConfigurationSaved),
        "expected ConfigurationSaved, got {:?}: {:?}",
        receipt.outcome,
        receipt.message
    );
    assert!(!owner.faulted);
    let saved_id = editor_cmd
        .selected
        .clone()
        .expect("selected preset id populated");
    assert!(saved_id.starts_with("user_") && saved_id.len() == 37);
    assert_eq!(prefs["SelectedTuningPreset"], json!(saved_id));
    let cmd_file = profile_file(&root_cmd, &saved_id).unwrap();
    let cmd_raw = bytes(&cmd_file).unwrap().expect("action=6 file exists");
    let cmd_preset: Preset = parse(&cmd_raw).unwrap();
    assert_eq!(cmd_preset.id, saved_id);
    assert_eq!(cmd_preset.name, "空根动作六");
    assert_eq!(json!(cmd_preset.profile), json!(profile));
    assert!(root_cmd.join("preferences.json").is_file());
    println!(
        "TRACE:{{\"case\":\"d_green_empty_root_and_action6\",\"savedId\":{},\"passed\":true}}",
        json!(saved_id)
    );
}

#[test]
fn d_green_existing_dir_overwrite_and_preserve_other_presets() {
    let root = fixture_root("green_existing_overwrite");
    let profiles_dir = root.join("profiles");
    fs::create_dir_all(&profiles_dir).unwrap();
    let (snap, profile, _) = load_pure_snapshot_and_profile();
    let editor = TuningEditor::new(root.clone());

    let sibling = make_preset("user_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", "兄弟方案", profile.clone());
    editor.save(&sibling, &snap).unwrap();
    let sibling_path = profiles_dir.join("user_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.json");
    let sibling_bytes_before = fs::read(&sibling_path).unwrap();

    let target_v1 = make_preset("preset_balance", "旧均衡", profile.clone());
    editor.save(&target_v1, &snap).unwrap();

    let mut updated_profile = profile.clone();
    updated_profile.pl1 = (updated_profile.pl1 - 5).max(15);
    let target_v2 = make_preset("preset_balance", "新均衡", updated_profile.clone());
    editor.save(&target_v2, &snap).unwrap();

    let target_path = profiles_dir.join("preset_balance.json");
    let read_target: Preset = parse(&bytes(&target_path).unwrap().unwrap()).unwrap();
    assert_eq!(read_target.name, "新均衡");
    assert_eq!(read_target.profile.pl1, updated_profile.pl1);

    let sibling_bytes_after = fs::read(&sibling_path).unwrap();
    assert_eq!(sibling_bytes_after, sibling_bytes_before, "other preset must remain byte-for-byte intact");
    assert_eq!(count_tmp_files(&profiles_dir), 0);
    println!("TRACE:{{\"case\":\"d_green_existing_overwrite_preserve_sibling\",\"passed\":true}}");
}

#[test]
fn d_green_invalid_id_name_and_parent_path_rejected_without_creating_profiles() {
    let (snap, profile, _) = load_pure_snapshot_and_profile();

    // Invalid IDs on empty root -> rejected before creating profiles.
    let root_bad_id = fixture_root("green_invalid_ids");
    let editor_id = TuningEditor::new(root_bad_id.clone());
    for bad_id in [
        "",
        "../escape",
        "..\\escape",
        "preset_unknown",
        "user_short",
        "user_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "user_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/../x",
    ] {
        let p = make_preset(bad_id, "合法名称", profile.clone());
        let err = editor_id.save(&p, &snap).expect_err("invalid id must fail");
        assert!(err.contains("方案标识无效"), "unexpected err for {bad_id}: {err}");
    }
    assert!(!root_bad_id.join("profiles").exists(), "invalid ID must not create profiles dir");

    // Invalid names on empty root -> rejected before creating profiles.
    let root_bad_name = fixture_root("green_invalid_names");
    let editor_name = TuningEditor::new(root_bad_name.clone());
    for bad_name in ["", "   ", "超过十二个字符的方案名称测试", "bad\nname"] {
        let p = make_preset("preset_balance", bad_name, profile.clone());
        assert!(editor_name.save(&p, &snap).is_err());
    }
    assert!(!root_bad_name.join("profiles").exists(), "invalid name must not create profiles dir");

    // Invalid parent paths (relative root & parent-dir '..' component).
    let valid_preset = make_preset("preset_balance", "合法名称", profile.clone());
    let rel_editor = TuningEditor::new(PathBuf::from("relative_non_absolute_root"));
    let rel_err = rel_editor.save(&valid_preset, &snap).expect_err("relative root must fail");
    assert!(rel_err.contains("非根绝对路径"), "unexpected relative err: {rel_err}");

    let root_dotdot_base = fixture_root("green_dotdot_guard");
    let dotdot_root = root_dotdot_base.join("sub").join("..").join("escaped");
    let dotdot_editor = TuningEditor::new(dotdot_root);
    let dotdot_err = dotdot_editor.save(&valid_preset, &snap).expect_err("dotdot root must fail");
    assert!(dotdot_err.contains("相对分量"), "unexpected dotdot err: {dotdot_err}");
    assert!(!root_dotdot_base.join("escaped").exists());

    // Drive root itself is rejected by validate_directory.
    assert!(validate_directory(Path::new(r"D:\")).is_err());
    println!("TRACE:{{\"case\":\"d_green_invalid_id_name_parent_path\",\"passed\":true}}");
}

#[test]
fn d_green_reparse_parent_dir_and_abnormal_target_leaf() {
    let (snap, profile, _) = load_pure_snapshot_and_profile();
    let preset = make_preset("preset_balance", "重解析测试", profile.clone());

    // 1) Reparse-point profiles directory (NTFS directory junction, works without admin).
    let root_junc = fixture_root("green_reparse_profiles_dir");
    let target_dir = root_junc.join("junction_target");
    fs::create_dir_all(&target_dir).unwrap();
    let profiles_junc = root_junc.join("profiles");
    let mk_j = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &profiles_junc.to_string_lossy(),
            &target_dir.to_string_lossy(),
        ])
        .output()
        .expect("invoke mklink /J");
    assert!(
        mk_j.status.success(),
        "mklink /J failed: {:?}",
        String::from_utf8_lossy(&mk_j.stderr)
    );
    let jmeta = fs::symlink_metadata(&profiles_junc).unwrap();
    assert!(
        jmeta.file_attributes() & 0x400 != 0,
        "profiles junction must carry FILE_ATTRIBUTE_REPARSE_POINT"
    );

    let editor_junc = TuningEditor::new(root_junc.clone());
    let jerr = editor_junc
        .save(&preset, &snap)
        .expect_err("reparse profiles directory must be rejected");
    assert!(
        jerr.contains("链接或重解析点"),
        "expected reparse rejection, got: {jerr}"
    );
    assert_eq!(
        fs::read_dir(&target_dir).unwrap().count(),
        0,
        "junction target must remain untouched"
    );

    // 2) Reparse-point ancestor directory (<ancestor_junction>\nested\profiles).
    let root_anc = fixture_root("green_reparse_ancestor");
    let anc_target = root_anc.join("real_target");
    fs::create_dir_all(&anc_target).unwrap();
    let anc_link = root_anc.join("anc_link");
    let mk_anc = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &anc_link.to_string_lossy(),
            &anc_target.to_string_lossy(),
        ])
        .output()
        .expect("invoke mklink /J for ancestor");
    assert!(mk_anc.status.success());
    let editor_anc = TuningEditor::new(anc_link.join("nested"));
    let aerr = editor_anc
        .save(&preset, &snap)
        .expect_err("reparse ancestor directory must be rejected");
    assert!(aerr.contains("链接或重解析点"), "unexpected ancestor err: {aerr}");
    assert_eq!(fs::read_dir(&anc_target).unwrap().count(), 0);

    // 3) Abnormal non-file target leaf (pre-existing directory named preset_balance.json).
    let root_dir_leaf = fixture_root("green_dir_target_leaf");
    let leaf_as_dir = root_dir_leaf.join("profiles").join("preset_balance.json");
    fs::create_dir_all(&leaf_as_dir).unwrap();
    let editor_dir_leaf = TuningEditor::new(root_dir_leaf.clone());
    let derr = editor_dir_leaf
        .save(&preset, &snap)
        .expect_err("directory at target leaf must be rejected");
    assert!(derr.contains("预设不是普通文件"), "unexpected dir-leaf err: {derr}");
    assert!(leaf_as_dir.is_dir());
    assert_eq!(count_tmp_files(&root_dir_leaf.join("profiles")), 0);

    // 4) File symlink target leaf: attempt cleanly as normal user; never elevate/modify ACLs.
    let root_file_sym = fixture_root("green_file_symlink_leaf");
    fs::create_dir_all(root_file_sym.join("profiles")).unwrap();
    let external_file = root_file_sym.join("outside.json");
    fs::write(&external_file, b"{\"untouched\":true}").unwrap();
    let leaf_sym = root_file_sym.join("profiles").join("preset_balance.json");
    let mk_f = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            &leaf_sym.to_string_lossy(),
            &external_file.to_string_lossy(),
        ])
        .output()
        .expect("invoke mklink for file symlink");
    if mk_f.status.success()
        && fs::symlink_metadata(&leaf_sym)
            .map(|m| m.file_attributes() & 0x400 != 0)
            .unwrap_or(false)
    {
        let editor_sym = TuningEditor::new(root_file_sym.clone());
        let serr = editor_sym
            .save(&preset, &snap)
            .expect_err("file symlink target leaf must be rejected");
        assert!(serr.contains("预设不是普通文件"), "unexpected file-symlink err: {serr}");
        assert_eq!(fs::read(&external_file).unwrap(), b"{\"untouched\":true}");
        println!("TRACE:{{\"case\":\"d_green_file_symlink_leaf\",\"status\":\"RUNTIME_VERIFIED_REJECTED\",\"error\":{}}}", json!(serr));
    } else {
        println!(
            "TRACE:{{\"case\":\"d_green_file_symlink_leaf\",\"status\":\"UNAVAILABLE_IN_CURRENT_ENV\",\"mklinkExit\":{:?},\"stdout\":{},\"stderr\":{}}}",
            mk_f.status.code(),
            json!(String::from_utf8_lossy(&mk_f.stdout).trim()),
            json!(String::from_utf8_lossy(&mk_f.stderr).trim())
        );
    }

    // Clean up junctions cleanly before returning (remove junction entries only, not targets).
    let _ = fs::remove_dir(&profiles_junc);
    let _ = fs::remove_dir(&anc_link);
    println!("TRACE:{{\"case\":\"d_green_reparse_parent_and_leaf\",\"passed\":true}}");
}

#[test]
fn d_green_locked_target_file_failure_preserves_original_and_cleans_tmp() {
    let root = fixture_root("green_locked_target");
    let (snap, profile, _) = load_pure_snapshot_and_profile();
    let editor = TuningEditor::new(root.clone());

    let original = make_preset("preset_balance", "原始锁定方案", profile.clone());
    editor.save(&original, &snap).unwrap();
    let path = root.join("profiles").join("preset_balance.json");
    let original_bytes = fs::read(&path).unwrap();

    // Hold an exclusive handle (share_mode = 0) so MoveFileExW fails with sharing violation.
    let lock_handle = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .expect("open target exclusively");

    let mut modified_profile = profile.clone();
    modified_profile.pl1 = (modified_profile.pl1 - 5).max(15);
    let modified = make_preset("preset_balance", "覆盖失败方案", modified_profile);
    let err = editor
        .save(&modified, &snap)
        .expect_err("locked target file must fail atomic replacement");
    drop(lock_handle);

    assert!(err.starts_with("Cannot save "), "unexpected lock error: {err}");
    let after_bytes = fs::read(&path).unwrap();
    assert_eq!(after_bytes, original_bytes, "original file bytes must be preserved after locked write failure");
    assert_eq!(count_tmp_files(&root.join("profiles")), 0, "temporary .tmp.* file must be cleaned up");
    println!(
        "TRACE:{{\"case\":\"d_green_locked_target_preserves_original\",\"error\":{},\"passed\":true}}",
        json!(err)
    );
}
