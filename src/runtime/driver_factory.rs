//! 应用选择目标平台驱动；SDK 本身不依赖任何具体硬件库。

use interconnect_core::driver_api::{BleAdapterInfo, BleDriver, BoxFuture};
use interconnect_core::sdk::{InterconnectEngine, ble::BleDriverFactory};
use std::sync::Arc;

struct PlatformBleDriverFactory;

impl BleDriverFactory for PlatformBleDriverFactory {
    fn open(&self) -> BoxFuture<'_, anyhow::Result<Arc<dyn BleDriver>>> {
        Box::pin(open_ble_driver())
    }
}

/// 保留设备发现与其他业务的蓝牙驱动，不再发布旧互传 GATT 服务。
pub(super) fn register_ble_extensions(engine: &InterconnectEngine) -> anyhow::Result<()> {
    engine.register_ble_driver_factory(Arc::new(PlatformBleDriverFactory))?;
    Ok(())
}

pub(super) async fn open_ble_driver() -> anyhow::Result<Arc<dyn BleDriver>> {
    #[cfg(target_os = "linux")]
    {
        use interconnect_driver_linux::ble::{LinuxBleDriver, LinuxNotificationMode};
        let mode = if cfg!(feature = "linux-acquire-notify") {
            LinuxNotificationMode::VerifiedAcquireNotify
        } else {
            LinuxNotificationMode::CompatibleBroadcast
        };
        Ok(Arc::new(LinuxBleDriver::with_notification_mode(mode).await?))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Arc::new(interconnect_driver_macos::ble::MacosBleDriver::new().await?))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Arc::new(interconnect_driver_windows::ble::WindowsBleDriver::new().await?))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        anyhow::bail!("该平台未实现 BLE 驱动")
    }
}

pub(super) async fn probe_ble_adapter() -> anyhow::Result<BleAdapterInfo> {
    #[cfg(target_os = "linux")]
    {
        interconnect_driver_linux::ble::probe_adapter_info().await
    }
    #[cfg(target_os = "macos")]
    {
        interconnect_driver_macos::ble::probe_adapter_info().await
    }
    #[cfg(target_os = "windows")]
    {
        interconnect_driver_windows::ble::probe_adapter_info().await
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        anyhow::bail!("该平台未实现 BLE 驱动")
    }
}
