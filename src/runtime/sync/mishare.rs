//! 小米互传仅使用已认证的局域网路由，Express TCP 与 KCP 在同一条控制通道上协商。

use crate::runtime::Runtime;
use crate::host::logging::{Reason, Stage, Timer};
use super::fallback_persisted_kcp_addr;
use super::devices::peer_did_for_short_id_in_account;
use anyhow::Context;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

impl Runtime {
    pub(crate) fn send_mishare_to_device(
        self: &Arc<Self>,
        file_path: &Path,
        meta: &crate::services::file_transfer::protocol::FileTransferMetaRequest,
        target: &str,
    ) -> anyhow::Result<(String, &'static str)> {
        let transfer_id = meta.transfer_id.as_str();
        let account_generation = self.account_session_generation();
        let stop = self.engine.stop_token();
        let mode = self.device_mode();
        if self.file_transfer.is_cancelled(transfer_id) {
            anyhow::bail!("MiShare transfer cancelled by user");
        }
        let devices = self.current_visible_discovered_devices();
        let matched_device = super::select_mishare_target(&devices, target)?.cloned();
        if target.trim().is_empty() && matched_device.is_none() { anyhow::bail!("没有可自动选择的手机或平板"); }

        let target_name = matched_device
            .as_ref()
            .map(|d| d.device_name.clone())
            .unwrap_or_else(|| target.to_string());
        let data_dir = self.identity_data_dir();
        let account = self.current_credential();
        let target_id = matched_device.as_ref().map_or(target, |d| d.device_id.as_str());
        let peer_did = account.as_ref().and_then(|account| {
            peer_did_for_short_id_in_account(&data_dir, target_id, &account.user_id)
        });
        let token = stop.context("互传所属 SDK 运行代次未就绪")?;
        let active = || !token.is_stopped()
            && !self.file_transfer.is_cancelled(transfer_id)
            && self.account_session_generation() == account_generation
            && self.cross_device_flow_enabled();
        anyhow::ensure!(active(), "互传已取消");
        anyhow::ensure!(matched_device.is_some(), "未找到设备，请确认手机与电脑处于同一局域网");
        let pin = peer_did.as_deref().and_then(interconnect_core::sdk::protocol::peer::ShortDeviceId::from_cert_did);
        let connected = pin.or_else(|| self.resolve_sdk_peer(target_id)).filter(|id| {
            self.engine.snapshot().message_center_peers.iter().any(|entry| {
                entry.peer.short_id == *id && entry.medium == interconnect_core::sdk::MediumKind::Wlan
            })
        });
        let peer = if let Some(peer) = connected {
            peer
        } else {
            // 缓存的局域网地址只有在已知证书标识时才允许使用。
            let task = match self.engine.connect_discovered_peer_with_pin(target_id, pin) {
                Ok(task) => Ok(task),
                Err(error) if crate::runtime::sdk_errors::permits_cached_endpoint(error.code()) => {
                    let endpoint = fallback_persisted_kcp_addr(
                        &data_dir, target_id, account.as_ref().map(|a| a.user_id.as_str()),
                    );
                    match (pin, endpoint) {
                        (Some(id), Some(addr)) => self.engine.connect_verified_endpoint(id, addr),
                        _ => Err(error),
                    }
                }
                Err(error) => Err(error),
            }.context("无法建立局域网连接，请确认手机与电脑处于同一局域网")?;
            let deadline = Instant::now() + Duration::from_secs(25);
            loop {
                if !active() {
                    task.cancel();
                    anyhow::bail!("互传认证等待已取消");
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                let snapshot = task.wait_ready(remaining.min(Duration::from_millis(100)));
                if snapshot.state == interconnect_core::sdk::ConnectionState::Ready {
                    break snapshot.peer.context("SDK 就绪连接缺少认证对端")?.short_id;
                }
                if snapshot.state.is_terminal() {
                    let failure = snapshot.failure.context("互传连接终止但缺少失败原因")?;
                    anyhow::bail!("局域网连接失败（{}）：{}", failure.code.as_str(), failure.detail);
                }
                if Instant::now() >= deadline && task.cancel() {
                    anyhow::bail!("等待局域网认证超时，请确认手机与电脑处于同一局域网");
                }
            }
        };
        anyhow::ensure!(active(), "互传认证等待已取消");
        let routes = self.engine.routing_handle().context("互传所属认证路由已撤销")?;
        self.file_transfer.set_transfer_context(transfer_id, &target_name, "Wi-Fi", Some(file_path));
        let timer = Timer::start(Stage::Wlan);
        let result = self.file_transfer.send_file_via_native_wlan(
            &routes, peer, file_path, meta.clone(), &self.device_name(), mode.mishare().target,
        );
        timer.finish(result.is_err().then_some(Reason::Unavailable));
        result?;
        Ok((target_name, "continuity_kcp"))
    }
}
