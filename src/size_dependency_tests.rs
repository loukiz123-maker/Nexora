use super::*;

#[test]
fn known_library_hints_map_to_arch_packages() {
    assert_eq!(package_hint_for_library("libgtk-3.so.0"), Some("gtk3"));
    assert_eq!(package_hint_for_library("libavcodec.so.60"), Some("ffmpeg"));
    assert_eq!(package_hint_for_library("libmpv.so.2"), Some("mpv"));
    assert_eq!(package_hint_for_library("libnot-known.so.1"), None);
}

#[test]
fn source_size_counts_code_but_skips_git_build_and_personal_media() {
    use std::{fs, time::{SystemTime, UNIX_EPOCH}};
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("nexora-size-test-{}-{nonce}", std::process::id()));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("Media")).unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join("src/main.rs"), b"12345").unwrap();
    fs::write(root.join("Media/capture.mp4"), b"video bytes").unwrap();
    fs::write(root.join("target/output"), b"build bytes").unwrap();
    fs::write(root.join(".git/config"), b"git metadata").unwrap();

    assert_eq!(source_file_size(&root).unwrap(), 5);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn user_media_and_build_output_are_excluded_from_source_sizes() {
    assert!(is_excluded_source_path(std::path::Path::new("recordings/demo.wav")));
    assert!(is_excluded_source_path(std::path::Path::new("Media/capture.webm")));
    assert!(is_excluded_source_path(std::path::Path::new("target/release/app")));
    assert!(is_excluded_source_path(std::path::Path::new(".git/config")));
    assert!(!is_excluded_source_path(std::path::Path::new("src/main.rs")));
}
