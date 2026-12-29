//! 只展示 MacBook 独立证书的状态和申请入口。

use super::ControlCenterModal;
use crate::application_api::{DeviceProfileState, MacBookCredentials};
use crate::gpui_app::store::Confirmable;
use crate::gpui_app::{
    components::{tokens::{FONT_BODY_LG, FONT_CAPTION}, ui_button, ButtonSize, ButtonVariant},
    theme::ThemePalette,
};
use gpui::{div, prelude::*, px, Context, Div};

fn macbook_status(state: MacBookCredentials) -> &'static str {
    match state {
        MacBookCredentials::SignedOut => "未登录",
        MacBookCredentials::Missing => "未配置",
        MacBookCredentials::Present => "待校验",
        MacBookCredentials::Invalid => "校验失败",
        MacBookCredentials::Ready => "已就绪",
    }
}

pub(super) fn diagnostic_rows(state: DeviceProfileState) -> [(&'static str, String); 3] {
    [
        ("当前身份", "MacBook".into()),
        ("独立证书", macbook_status(state.macbook_credentials).into()),
        ("文件互传", "仅局域网".into()),
    ]
}

impl ControlCenterModal {
    pub(super) fn device_mode_row(&self, palette: ThemePalette, cx: &Context<Self>) -> Div {
        let profile = self.snapshot(cx).device_profile;
        let status = macbook_status(profile.macbook_credentials);
        let description = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .debug_selector(|| "settings-device-mode-title".into())
                    .text_size(px(FONT_BODY_LG))
                    .text_color(palette.text_primary)
                    .child("MacBook"),
            )
            .child(
                div()
                    .debug_selector(|| "settings-device-mode-summary".into())
                    .text_size(px(FONT_CAPTION))
                    .text_color(palette.text_secondary)
                    .child(format!("独立证书{status} · 仅局域网互传")),
            );
        div()
            .w_full()
            .py_2()
            .flex()
            .flex_col()
            .gap_1()
            .border_b_1()
            .border_color(palette.surface_hover)
            .child(description)
            .when(
                profile.macbook_credentials == MacBookCredentials::Missing
                    && self.snapshot(cx).logged_in,
                |row| row.child(self.enrolment_row(palette, cx)),
            )
    }

    fn enrolment_row(&self, palette: ThemePalette, cx: &Context<Self>) -> Div {
        let generation = self.client.account().generation();
        let key = format!("macbook-enrol-{generation}");
        let confirming = self.confirm.as_deref() == Some(&key);
        let label = if confirming { "确认向小米申请" } else { "申请独立证书" };
        div().w_full().flex().items_center().justify_between().gap_2().py_1()
            .child(div().flex_1().min_w_0().text_size(px(FONT_CAPTION)).text_color(palette.text_secondary)
                .child(if confirming {
                    "将用当前小米账号向小米申请新的 MacBook 证书，保留电脑证书。"
                } else {
                    "首次使用须申请独立证书，完成后即可连接同一局域网的设备。"
                }))
            .child(ui_button("ctrl-enrol-macbook", label,
                if confirming { ButtonVariant::AccentTint } else { ButtonVariant::Subtle },
                ButtonSize::Sm, palette)
                .debug_selector(|| "settings-enrol-macbook".into())
                .on_click(cx.listener(move |view, event: &gpui::ClickEvent, _, cx| {
                    // 确认说明必须已绘制，首次点击后的连击不能直接触发网络申请。
                    if event.click_count() > 1 || view.setting_in_progress
                        || view.client.account().generation() != generation
                        || view.snapshot(cx).device_profile.macbook_credentials != MacBookCredentials::Missing
                        || confirming != (view.confirm.as_deref() == Some(key.as_str()))
                        || !view.request_confirm(key.clone(), cx)
                    {
                        return;
                    }
                    view.show_toast("正在申请 MacBook 独立证书", cx);
                    view.update_setting(
                        |_| {},
                        move |client| async move { client.settings().enrol_new_macbook(generation).await },
                        Some("MacBook 独立证书已就绪"), "申请独立证书失败", cx,
                    );
                })))
    }

}
