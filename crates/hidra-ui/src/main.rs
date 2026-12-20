mod app;
mod assets;
mod model;
mod screens;
mod theme;

use app::AppState;
use iced::{Size, window};

fn main() -> iced::Result {
    let mut application = iced::application(AppState::new, AppState::update, AppState::view)
        .title(AppState::title)
        .theme(AppState::iced_theme)
        .subscription(AppState::subscription)
        .window(window::Settings {
            size: Size::new(app::INITIAL_WINDOW_WIDTH, app::INITIAL_WINDOW_HEIGHT),
            min_size: Some(Size::new(app::MIN_WINDOW_WIDTH, app::MIN_WINDOW_HEIGHT)),
            decorations: true,
            icon: assets::window_icon(),
            ..Default::default()
        });

    for &bytes in assets::FONT_BYTES {
        application = application.font(bytes);
    }

    application.run()
}
