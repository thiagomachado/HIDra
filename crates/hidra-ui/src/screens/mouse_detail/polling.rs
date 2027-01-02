use iced::font::Weight;
use iced::widget::{Space, column, container, row, text};
use iced::{Element, Length, Padding};

use crate::app::Message;
use crate::components::tile::{option_tile, read_only_tile};
use crate::mouse_detail_model::PollingSectionView;
use crate::theme::{Palette, font_display, font_ui, section_card_style};

pub(super) fn polling_section<'a>(
    polling: &PollingSectionView,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let header = text("Polling Rate")
        .font(font_display(Weight::Semibold))
        .size(15)
        .color(palette.text_primary);

    let body: Element<'a, Message> = if !polling.supported.is_empty() {
        let cols = if polling.supported.len() <= 4 { 2 } else { 4 };
        let mut grid = column![].spacing(8).width(Length::Fill);
        for chunk in polling.supported.chunks(cols) {
            let mut tile_row = row![].spacing(8).width(Length::Fill);
            for item in chunk {
                let on_press = (polling.editable && !is_busy && !item.is_active)
                    .then_some(Message::SetPollingRate(item.hz));
                tile_row = tile_row.push(option_tile(
                    format!("{} Hz", item.hz),
                    item.is_active,
                    on_press,
                    palette,
                ));
            }
            for _ in 0..cols.saturating_sub(chunk.len()) {
                tile_row = tile_row.push(Space::new().width(Length::FillPortion(1)));
            }
            grid = grid.push(tile_row);
        }
        container(grid).max_width(420).width(Length::Fill).into()
    } else if let Some(hz) = polling.current_hz {
        container(read_only_tile(format!("{hz} Hz"), true, palette))
            .max_width(200)
            .width(Length::Fill)
            .into()
    } else {
        container(
            text("Polling rate is not reported by this device.")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, false))
        .into()
    };

    column![header, body].spacing(12).width(Length::Fill).into()
}
