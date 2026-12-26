use gpui::{prelude::*, *};

pub fn chrome() -> impl IntoElement {
    Chrome
}

#[derive(IntoElement)]
struct Chrome;

impl RenderOnce for Chrome {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        use WindowControlArea::*;
        // Segoe MDL2 Assets contains the system caption symbols on Windows 10 and 11.
        let maximize = if window.is_maximized() {
            "\u{e923}"
        } else {
            "\u{e922}"
        };
        div()
            .flex()
            .flex_1()
            .h_full()
            .child(div().flex_1().h_full().window_control_area(Drag))
            .child(control(Min, "\u{e921}"))
            .child(control(Max, maximize))
            .child(control(Close, "\u{e8bb}"))
    }
}

fn control(area: WindowControlArea, glyph: &'static str) -> impl IntoElement {
    // GPUI handles non-client button presses, double-clicks and Snap Layouts.
    div()
        .window_control_area(area)
        .w(px(46.))
        .flex_shrink_0()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .font_family("Segoe MDL2 Assets")
        .text_size(px(10.))
        .line_height(px(12.))
        .text_color(rgb(0x30312e))
        .hover(move |style| {
            if area == WindowControlArea::Close {
                style.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
            } else {
                style.bg(rgb(0xeff0ec))
            }
        })
        .child(glyph)
}
