//! Shared logical dimensions for the companion and the native video child.

use super::x11::Layout;

pub(super) const BAR_HEIGHT: f32 = 50.;

pub(super) fn panel_width(client_width: f32) -> f32 {
    (client_width * 0.29).clamp(384., 456.).min(client_width)
}

/// Keep the full client separate: closing the inspector need not generate
/// a ConfigureNotify, and a scale change must never shrink the child twice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Viewport {
    pub(super) client: Layout,
    pub(super) video: Layout,
}

impl Viewport {
    pub(super) fn new(client: Layout, scale: f32, inspector: bool) -> Self {
        let video = if inspector {
            let (width, height) = client.extent;
            let panel = panel_width(f32::from(width) / scale);
            // Reserve partial edge pixels for the companion's input shape.
            // X11 never accepts an empty child, even during transient resizes.
            let remaining =
                |size: u16, inset: f32| size.saturating_sub((inset * scale).ceil() as u16).max(1);
            Layout {
                extent: (remaining(width, panel), remaining(height, BAR_HEIGHT)),
            }
        } else {
            client
        };
        Self { client, video }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_host_intervalle_reserves_whole_device_pixels_only_while_open() {
        for (extent, scale, video) in [
            ((480, 540), 1., (96, 490)),
            ((1440, 900), 1., (1022, 850)),
            ((2479, 1292), 1., (2023, 1242)),
            ((1881, 1201), 1.3, (1335, 1136)),
            ((1920, 1080), 2., (1152, 980)),
            ((320, 49), 1., (1, 1)),
        ] {
            let client = Layout::new(extent, scale).unwrap().unwrap();
            assert_eq!(Viewport::new(client, scale, false).video, client);
            let viewport = Viewport::new(client, scale, true);
            assert_eq!(viewport.client.extent, extent);
            assert_eq!(viewport.video.extent, video);
        }
    }

    #[test]
    fn gpui_host_intervalle_panel_tracks_client_and_clamps_at_both_ends() {
        assert_eq!(BAR_HEIGHT, 50.);
        assert_eq!(panel_width(320.), 320.);
        assert_eq!(panel_width(480.), 384.);
        assert!((panel_width(1440.) - 417.6).abs() < 0.001);
        assert_eq!(panel_width(1920.), 456.);
    }
}
