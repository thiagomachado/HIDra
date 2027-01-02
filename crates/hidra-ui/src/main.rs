mod app;
mod assets;
mod components;
mod desktop;
mod model;
mod mouse_detail_model;
mod preferences;
mod screens;
mod theme;

use app::AppState;

fn main() -> iced::Result {
    #[cfg(target_os = "linux")]
    desktop::ensure_desktop_integration();

    let mut application = iced::application(AppState::new, AppState::update, AppState::view)
        .title(AppState::title)
        .theme(AppState::iced_theme)
        .subscription(AppState::subscription)
        .window(desktop::window_settings());

    for &bytes in assets::FONT_BYTES {
        application = application.font(bytes);
    }

    application.run()
}
