const SIDE_MIN: f32 = 156.0;
const SIDE_MAX: f32 = 320.0;
const CHAT_MIN: f32 = 300.0;
const VIDEO_MIN: f32 = 340.0;

/// Sidebar, chat and preview widths in logical pixels. Drag overrides are
/// preferences, so resizing the window never needs to rewrite saved widths.
pub fn widths(
    total: f32,
    sidebar: bool,
    theater: bool,
    side_width: Option<f32>,
    video_width: Option<f32>,
) -> (f32, f32, f32) {
    let total = total.max(0.0);
    if theater {
        return (0.0, 0.0, total);
    }

    // A transient undersized viewport can occur while opening or minimizing.
    // Hide navigation first, then shrink both panes proportionally if needed.
    let side_limit = (total - CHAT_MIN - VIDEO_MIN).min(SIDE_MAX);
    let side = if sidebar && side_limit >= SIDE_MIN {
        side_width
            .filter(|w| w.is_finite())
            .unwrap_or(204.0)
            .clamp(SIDE_MIN, side_limit)
    } else {
        0.0
    };
    let remaining = total - side;
    let video = if remaining >= CHAT_MIN + VIDEO_MIN {
        video_width
            .filter(|w| w.is_finite())
            .unwrap_or(remaining * 0.47)
            .clamp(VIDEO_MIN, remaining - CHAT_MIN)
    } else {
        remaining * (VIDEO_MIN / (CHAT_MIN + VIDEO_MIN))
    };
    (side, remaining - video, video)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_modes() {
        assert_eq!(widths(1204., true, false, None, None), (204., 530., 470.));
        assert_eq!(
            widths(1000., false, false, Some(300.), None),
            (0., 530., 470.)
        );
        assert_eq!(
            widths(1000., true, true, Some(300.), Some(500.)),
            (0., 0., 1000.)
        );
    }

    #[test]
    fn drag_limits_and_smallest_window() {
        assert_eq!(
            widths(1200., true, false, Some(-5.), Some(0.)),
            (156., 704., 340.)
        );
        assert_eq!(
            widths(1200., true, false, Some(500.), Some(1400.)),
            (320., 300., 580.)
        );
        assert_eq!(
            widths(920., true, false, Some(320.), Some(560.)),
            (280., 300., 340.)
        );
        assert_eq!(widths(920., true, false, None, None), (204., 376., 340.));
    }

    #[test]
    fn panes_fit_during_resizes() {
        for width in [0., 312., 639., 640., 795., 796., 920., 1111.5, 1920.] {
            for requested in [None, Some(0.), Some(310.), Some(3000.), Some(f32::NAN)] {
                let (side, chat, video) = widths(width, true, false, requested, requested);
                assert!((side + chat + video - width).abs() < 0.001);
                assert!(side == 0. || (SIDE_MIN..=SIDE_MAX).contains(&side));
                assert!(chat >= 0. && video >= 0.);
                if width >= CHAT_MIN + VIDEO_MIN {
                    assert!(chat >= CHAT_MIN && video >= VIDEO_MIN);
                }
            }
        }
    }
}
