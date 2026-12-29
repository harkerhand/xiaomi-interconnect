//! 设备详情中的活动投屏，操作绑定具体窗口。

use gpui::{div, prelude::*, px, Context, Div, FontWeight, SharedString, Stateful};

use super::{AppSnapshot, DeviceDetail, InterconnectView};
use crate::application_api::{MirrorNavigation, MirrorSession, MirrorState};
use crate::gpui_app::components::{
    ui_button, ButtonSize, ButtonVariant, FONT_BODY_COMPACT,
};

impl DeviceDetail<'_> {
    fn session_row(&self) -> Div {
        div()
            .w_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(self.palette.border)
            .py_3()
            .flex()
            .flex_col()
    }

    pub(super) fn mirror_controls(
        &self,
        snapshot: &AppSnapshot,
        cx: &mut Context<InterconnectView>,
    ) -> Vec<Stateful<Div>> {
        let mut rows: Vec<_> = snapshot
            .mirror_sessions
            .iter()
            .filter(|session| session.device_id.eq_ignore_ascii_case(&self.device.id))
            .enumerate()
            .map(|(index, session)| self.mirror_window(index, session, cx))
            .collect();
        // 协商阶段还没有可控制的窗口，仍需允许从概览停止整机投屏。
        if rows.is_empty() && self.mirroring {
            let frames =
                snapshot.mirror_frames_for_device(&self.device.id, &self.device.ip_addresses);
            rows.push(
                self.session_row()
                    .id("dev-detail-mirror-pending")
                    .text_size(px(FONT_BODY_COMPACT))
                    .text_color(self.palette.text_primary)
                    .child(if frames > 0 {
                        "正在投屏"
                    } else {
                        "正在连接投屏…"
                    }),
            );
        }
        rows
    }

    fn mirror_window(
        &self,
        index: usize,
        session: &MirrorSession,
        cx: &mut Context<InterconnectView>,
    ) -> Stateful<Div> {
        let palette = self.palette;
        let id = session.id;
        let label = if session.screen_id == 0 {
            "主屏".to_string()
        } else {
            format!("应用窗口 {}", session.screen_id)
        };
        let audio = session.audio_enabled;
        let audio_label = match (session.screen_id, audio) {
            (0, true) => "电脑发声",
            (0, false) => "手机发声",
            (_, true) => "本窗有声",
            (_, false) => "本窗静音",
        };
        let button = |key: &'static str, label: &'static str, variant| {
            ui_button(key, label, variant, ButtonSize::Sm, palette)
        };
        let nav = [
            ("mirror-back", "返回", MirrorNavigation::Back),
            ("mirror-home", "桌面", MirrorNavigation::Home),
            ("mirror-recents", "多任务", MirrorNavigation::Recents),
        ];
        self.session_row()
            .id(SharedString::from(format!("mirror-window-{}", id.0)))
            .debug_selector(|| format!("mirror-window-{index}"))
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex_grow(1.0)
                    .whitespace_nowrap()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(FONT_BODY_COMPACT))
                    .text_color(palette.text_primary)
                    .child(label),
            )
            .children(nav.into_iter().map(|(key, label, nav)| {
                button(key, label, ButtonVariant::Subtle).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.send_mirror_nav_command(id, nav, label, cx);
                    },
                ))
            }))
            .child(
                button(
                    "mirror-audio",
                    audio_label,
                    if audio {
                        ButtonVariant::AccentTint
                    } else {
                        ButtonVariant::Subtle
                    },
                )
                .debug_selector(|| format!("mirror-audio-{index}"))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_mirror_audio_routing(id, !audio, cx);
                })),
            )
            .when(session.state == MirrorState::Streaming, |row| {
                row.child(
                    button("mirror-idr", "刷新画面", ButtonVariant::AccentTint).on_click(
                        cx.listener(move |this, _, _, cx| this.request_mirror_keyframe(id, cx)),
                    ),
                )
            })
            .child(
                button(
                    "close-mirror-session",
                    "关闭此窗口",
                    ButtonVariant::DangerTint,
                )
                .on_click(cx.listener(move |this, _, _, cx| this.close_mirror_session(id, cx))),
            )
    }
}
