//! 投屏只通过 SDK 已认证的局域网控制通道建立会话。

mod native;

use super::fallback_persisted_kcp_addr;
use crate::runtime::Runtime;
use crate::services::mirror::protocol::{MIRROR_CAST_FULL_SERVICE_NAME, MIRROR_CAST_TRUST_LEVEL};
use anyhow::Context;
use interconnect_core::{driver_api::StopToken, sdk::ShortDeviceId};
use std::{sync::Arc, time::Duration};

const MIRROR_DATA_STARTUP_TIMEOUT: Duration = Duration::from_secs(25);

impl Runtime {
    /// 返回值表示投屏操作是否已提交。建链和播放失败由所属操作异步报告。
    pub(crate) fn send_xiaomi_mirror_cast(self: &Arc<Self>, target_device_id: &str) -> bool {
        let Some(stop) = self.engine.stop_token() else {
            return false;
        };
        if self.check_native_mirror_run(&stop).is_err() {
            return false;
        }
        let target = target_device_id.trim().to_string();
        let devices = self.current_visible_discovered_devices();
        let matched_device = if target.is_empty() {
            devices
                .iter()
                .find(|d| d.capabilities().screen_mirror && !d.kcp_socket_addresses().is_empty())
                .or_else(|| devices.iter().find(|d| d.capabilities().screen_mirror))
        } else {
            match super::resolve_visible_device(&devices, &target) {
                Ok(Some(device)) if !device.capabilities().screen_mirror => {
                    self.set_last_error("该设备不支持镜像投屏");
                    return false;
                }
                Ok(device) => device,
                Err(error) => {
                    self.set_last_error(format!("投屏目标无效：{error}"));
                    return false;
                }
            }
        }
        .cloned();
        let Some(matched_device) = matched_device else {
            return false;
        };
        // 关闭旧操作的 cast 租约，避免无请求标识的停止命令或迟到响应误投给新操作。
        if self
            .plugin_host
            .cast
            .operation_for(&matched_device.device_id)
            .is_some_and(|operation| operation.is_stopped())
        {
            if let (Some(peer), Some(routes)) = (
                self.resolve_sdk_peer(&matched_device.device_id),
                self.engine.routing_handle(),
            ) {
                if let Some(sender) =
                    routes.sender_for(&peer.to_string(), MIRROR_CAST_FULL_SERVICE_NAME)
                {
                    sender.close();
                }
            }
        }
        let mut targets = vec![matched_device.device_id.as_str(), target.as_str()];
        targets.extend(matched_device.ip_addresses.iter().map(String::as_str));
        let operation = self.plugin_host.cast.begin_operation(&targets, &stop);
        let worker_operation = operation.clone();
        use crate::host::logging::{Operation, Reason, Stage, Timer, Trace};
        let trace = Trace::background(Operation::Cast);
        let runtime = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("xiaomi-mirror-initiator".into())
            .spawn(move || trace.run(|| {
                let timer = Timer::start(Stage::Connect);
                if let Err(err) =
                    runtime.start_mirror_via_continuity_kcp(matched_device, &worker_operation)
                {
                    timer.finish(Some(if worker_operation.is_stopped() { Reason::Cancelled } else { Reason::Unavailable }));
                    tracing::warn!(%target, ?err, "投屏线路开通失败");
                    if !worker_operation.is_stopped() {
                        runtime.plugin_host.cast.finish_operation(&worker_operation);
                        runtime.set_last_error(format!("投屏连接失败：{err}"));
                    }
                } else {
                    timer.finish(None);
                }
            }))
            .is_ok();
        if !spawned {
            self.plugin_host.cast.finish_operation(&operation);
        }
        spawned
    }

    fn start_mirror_via_continuity_kcp(
        self: &Arc<Self>,
        matched_device: crate::continuity::discovery::mdns::DiscoveredXiaomiDevice,
        stop: &Arc<StopToken>,
    ) -> anyhow::Result<()> {
        self.check_native_mirror_run(stop)?;
        let data_dir = self.identity_data_dir();
        let dev_id_upper = matched_device.device_id.trim().to_ascii_uppercase();
        let peer_did = self.current_credential().and_then(|account| {
            super::devices::peer_did_for_short_id_in_account(
                &data_dir,
                &dev_id_upper,
                &account.user_id,
            )
        });
        let pin = peer_did.as_deref().and_then(ShortDeviceId::from_cert_did);
        let peer = match self.ready_native_mirror_peer(&matched_device, pin) {
            Some(peer) => peer,
            None => {
                let interfaces = crate::platform::net_interfaces::ipv4_interfaces()?;
                let addr = matched_device.kcp_socket_addresses().into_iter().find(|addr| {
                    crate::continuity::transport::p2p::is_on_active_local_subnet(*addr, &interfaces)
                }).or_else(|| fallback_persisted_kcp_addr(
                    &data_dir, &matched_device.device_id,
                    self.current_credential().as_ref().map(|token| token.user_id.as_str()),
                ));
                self.wait_native_mirror_peer(&matched_device, pin, addr, stop)
                    .context("请确认投屏设备与电脑处于同一局域网")?
            }
        };
        self.open_native_mirror_cast(&peer, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::mirror::session::CastSessionState;

    #[test]
    fn old_operation_cleanup_cannot_stop_restarted_cast() {
        let cast = crate::services::mirror::session::CastSession::new();
        let parent = StopToken::default();
        let first = cast.begin_operation(&["FIXTURE_PHONE", "fixture-alias"], &parent);
        let next = cast.begin_operation(&["FIXTURE_PHONE", "fixture-alias"], &parent);
        assert!(first.is_stopped());
        assert_eq!(
            cast.state_for_operation(&first),
            CastSessionState::Terminated
        );
        assert_eq!(
            cast.state_for_operation(&next),
            CastSessionState::Negotiating
        );
        cast.finish_operation(&first);
        assert!(!next.is_stopped());
        assert!(cast.is_operation_active("fixture-alias"));
        cast.stop_device("FIXTURE_PHONE");
        assert!(next.is_stopped());
    }
}
