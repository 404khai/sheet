use super::*;

#[test]
fn launch_checks_follow_the_preference_and_do_not_shorten_downloads() {
    let automatic = config(true).expect("updater config");
    assert!(automatic.auto_check);
    assert!(automatic.initial_delay.is_zero());
    assert!(!config(false).expect("updater config").auto_check);
    assert!(automatic.effective_manifest_timeout() < rune_update::config::DEFAULT_MANIFEST_TIMEOUT);
    assert_eq!(automatic.effective_download_timeout(), rune_update::config::DEFAULT_DOWNLOAD_TIMEOUT);
}
