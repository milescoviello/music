//! The sign-in the phone hands over from its Keychain, which the engine never saves, is
//! where the engine finds the analysis service: beside the server, at its port.

use music_core::keychain::StoredCredentials;
use music_core::paths::Paths;
use music_core::settings::Settings;
use music_engine::app::App;

#[tokio::test]
async fn the_phones_sign_in_points_the_analysis_service_at_its_server() {
    let dir = std::env::temp_dir().join(format!("phone-sign-in-{}", uuid::Uuid::new_v4()));
    let app = App::with(Paths::new(Some(dir.clone()), Some(dir.clone())), Settings::memory());
    app.use_credentials(Some(StoredCredentials {
        base_url: "http://music.example.test:4533".into(),
        username: "tester".into(),
        password: "secret".into(),
    }));
    assert_eq!(
        app.sonic.configuration().base_url.as_str(),
        "http://music.example.test:8650/"
    );
    app.use_credentials(None);
    assert_eq!(app.sonic.configuration().base_url.as_str(), "http://localhost:8650/");
    let _ = std::fs::remove_dir_all(dir);
}
