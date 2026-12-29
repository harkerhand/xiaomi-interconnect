//! 关于页展示服务状态、项目来源和后台退出控制。

use gpui::{
    div, img, point, prelude::*, px, svg, App, BoxShadow, ClickEvent, Context, Div,
    InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, StyledImage, Svg, Window,
};

use super::{
    layout::{card, card_action_button},
    ControlCenterModal,
};
use crate::application_api::SystemApi;
use crate::gpui_app::assets::{app_icon, embedded_image_source};
use crate::gpui_app::components::tokens::{
    FONT_BODY_LG, FONT_BODY_SM, FONT_CAPTION, FONT_CAPTION_COMPACT, FONT_DEVICE_NAME,
    RADIUS_CARD_SM,
};
use crate::gpui_app::components::ui_section_label;
use crate::gpui_app::store::Confirmable;
use crate::gpui_app::theme::ThemePalette;

const PROJECT_REPO_DISPLAY: &str = "github.com/YunZiA/xiaomi-interconnect";
const PROJECT_REPO_URL: &str = "https://github.com/YunZiA/xiaomi-interconnect";
const PROJECT_LICENSE_NAME: &str = "GNU AGPL-3.0-only";
const PROJECT_LICENSE_URL: &str = "https://github.com/YunZiA/xiaomi-interconnect/blob/main/LICENSE";
const PROJECT_AUTHOR_NAME: &str = "YunZiA";
const PROJECT_AUTHOR_URL: &str = "https://github.com/YunZiA";
const PROJECT_CONTRIBUTORS_URL: &str =
    "https://github.com/YunZiA/xiaomi-interconnect/graphs/contributors";

/// 品牌卡右侧的后台协同服务状态，集中派生胶囊文案、圆点与底色。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ServiceBadgeState {
    Running,
    Paused,
    Stopped,
}

/// 品牌区后台运行状态胶囊，以语义圆点与简短标签区分服务状态。
fn status_pill(state: ServiceBadgeState, palette: ThemePalette) -> Div {
    let (label, bg, fg, dot) = match state {
        ServiceBadgeState::Running => (
            "运行中",
            palette.connected_bg,
            palette.connected,
            palette.connected,
        ),
        ServiceBadgeState::Paused => (
            "已暂停",
            palette.subtle_btn_bg,
            palette.text_secondary,
            palette.offline_dot,
        ),
        ServiceBadgeState::Stopped => (
            "未运行",
            palette.subtle_btn_bg,
            palette.text_muted,
            palette.offline_dot,
        ),
    };

    div()
        .debug_selector(|| "about-service-status".into())
        .flex_shrink_0()
        .whitespace_nowrap()
        .h(px(24.0))
        .px_2p5()
        .rounded_full()
        .bg(bg)
        .flex()
        .items_center()
        .gap_1p5()
        .child(div().size(px(6.0)).flex_shrink_0().rounded_full().bg(dot))
        .child(
            div()
                .text_size(px(FONT_CAPTION_COMPACT))
                .line_height(px(16.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(fg)
                .child(label),
        )
}

/// 整行点击项的行尾 16px 轻量图标，随行悬停同步提亮。
fn trailing_indicator(icon_path: &'static str, group_name: &'static str, palette: ThemePalette) -> Svg {
    svg()
        .path(icon_path)
        .size(px(16.))
        .flex_shrink_0()
        .text_color(palette.text_muted)
        .group_hover(group_name, move |s| s.text_color(palette.text_primary))
}

impl ControlCenterModal {
    pub(super) fn render_control_tab_about(
        &self,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let quit_confirming = self.confirm.as_deref() == Some("ctrl_shutdown_daemon");
        let snapshot = self.snapshot(cx);
        let service_state = if !snapshot.cross_device_flow_enabled {
            ServiceBadgeState::Paused
        } else if snapshot.service_running {
            ServiceBadgeState::Running
        } else {
            ServiceBadgeState::Stopped
        };
        let brand_subtitle = format!("v{}", snapshot.app_version);
        let version_value = format!("v{} ({})", snapshot.app_version, snapshot.build_id);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(self.render_about_brand_card(service_state, brand_subtitle, palette, cx))
            .child(self.render_about_project_section(version_value, palette, cx))
            .child(
                card_action_button(
                    "ctrl-shutdown-daemon-btn",
                    "停止并退出",
                    "确认退出",
                    quit_confirming,
                    palette,
                )
                .debug_selector(|| "settings-quit".into())
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.request_confirm("ctrl_shutdown_daemon", cx) {
                        return;
                    }
                    this.client.system().shutdown();
                    window.remove_window();
                    cx.quit();
                })),
            )
    }

    fn render_about_brand_card(
        &self,
        service_state: ServiceBadgeState,
        subtitle: String,
        palette: ThemePalette,
        cx: &App,
    ) -> Div {
        card(palette)
            .debug_selector(|| "about-brand-card".into())
            .h(px(76.0))
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .debug_selector(|| "about-brand-icon".into())
                            .size(px(44.0))
                            .flex_shrink_0()
                            .rounded(px(RADIUS_CARD_SM))
                            .border_1()
                            .border_color(palette.surface_hover)
                            .shadow(vec![BoxShadow {
                                color: palette.shadow_sm,
                                blur_radius: px(6.0),
                                spread_radius: px(0.0),
                                offset: point(px(0.0), px(2.0)),
                                inset: false,
                            }])
                            .child(
                                img(embedded_image_source(app_icon().as_ref(), cx))
                                    .size_full()
                                    .rounded(px(RADIUS_CARD_SM))
                                    .object_fit(gpui::ObjectFit::Cover),
                            ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .debug_selector(|| "about-brand-title".into())
                                    .truncate()
                                    .text_size(px(FONT_DEVICE_NAME))
                                    .line_height(px(22.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(palette.text_primary)
                                    .child("小米互联"),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "about-brand-version".into())
                                    .truncate()
                                    .text_size(px(FONT_CAPTION))
                                    .line_height(px(16.0))
                                    .text_color(palette.text_secondary)
                                    .child(subtitle),
                            ),
                    ),
            )
            .child(status_pill(service_state, palette))
    }

    fn render_about_project_section(
        &self,
        version_value: String,
        palette: ThemePalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let version_to_copy = version_value.clone();
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(ui_section_label("项目", palette))
            .child(
                card(palette)
                    .child(Self::about_action_row(
                        "about-version-row",
                        "about-version-group",
                        "about-version-copy",
                        "当前版本",
                        version_value,
                        "icons/copy.svg",
                        false,
                        palette,
                        cx.listener(move |this, _, _, cx| {
                            this.services.copy_text_with_toast(
                                version_to_copy.clone(),
                                "已复制版本信息",
                                cx,
                            );
                        }),
                    ))
                    .child(Self::about_action_row(
                        "about-repo-row",
                        "about-repo-group",
                        "about-repo-link",
                        "原项目仓库",
                        PROJECT_REPO_DISPLAY.to_owned(),
                        "icons/chevron_right.svg",
                        false,
                        palette,
                        |_, _, _| SystemApi::open_external_url(PROJECT_REPO_URL),
                    ))
                    .child(Self::about_action_row(
                        "about-fork-row",
                        "about-fork-group",
                        "about-fork-link",
                        "二次开发仓库",
                        "github.com/harkerhand/xiaomi-interconnect".to_owned(),
                        "icons/chevron_right.svg",
                        false,
                        palette,
                        |_, _, _| SystemApi::open_external_url("https://github.com/harkerhand/xiaomi-interconnect"),
                    ))
                    .child(Self::about_action_row(
                        "about-license-row",
                        "about-license-group",
                        "about-license-link",
                        "开源协议",
                        PROJECT_LICENSE_NAME.to_owned(),
                        "icons/chevron_right.svg",
                        false,
                        palette,
                        |_, _, _| SystemApi::open_external_url(PROJECT_LICENSE_URL),
                    ))
                    .child(Self::about_action_row(
                        "about-author-row",
                        "about-author-group",
                        "about-author-link",
                        "原作者",
                        PROJECT_AUTHOR_NAME.to_owned(),
                        "icons/chevron_right.svg",
                        false,
                        palette,
                        |_, _, _| SystemApi::open_external_url(PROJECT_AUTHOR_URL),
                    ))
                    .child(Self::about_action_row(
                        "about-fork-author-row",
                        "about-fork-author-group",
                        "about-fork-author-link",
                        "二次开发",
                        "harkerhand".to_owned(),
                        "icons/chevron_right.svg",
                        false,
                        palette,
                        |_, _, _| SystemApi::open_external_url("https://github.com/harkerhand"),
                    ))
                    .child(Self::about_action_row(
                        "about-contributors-row",
                        "about-contributors-group",
                        "about-contributors-link",
                        "贡献者",
                        String::new(),
                        "icons/chevron_right.svg",
                        true,
                        palette,
                        |_, _, _| SystemApi::open_external_url(PROJECT_CONTRIBUTORS_URL),
                    )),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn about_action_row(
        row_id: &'static str,
        group_name: &'static str,
        selector: &'static str,
        label: &'static str,
        value: String,
        icon_path: &'static str,
        is_last: bool,
        palette: ThemePalette,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(row_id)
            .debug_selector(move || selector.into())
            .group(group_name)
            .w_full()
            .h(px(48.0))
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .when(!is_last, |r| {
                r.border_b_1().border_color(palette.surface_hover)
            })
            .on_click(on_click)
            .child(
                div()
                    .flex_shrink_0()
                    .mr_1()
                    .text_size(px(FONT_BODY_LG))
                    .text_color(palette.text_primary)
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_size(px(FONT_BODY_SM))
                    .text_color(palette.text_secondary)
                    .group_hover(group_name, move |s| s.text_color(palette.text_primary))
                    .child(value),
            )
            .child(trailing_indicator(icon_path, group_name, palette))
    }
}
