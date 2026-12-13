//! 音频输出设备：枚举播放设备、切换系统默认输出。
//!
//! 枚举用 `IMMDeviceEnumerator`（和 `music_volume` 同一套基础设施）；
//! 切换默认设备用 `IPolicyConfig::SetDefaultEndpoint`——这是未文档化接口，
//! 但所有音量切换工具（SoundSwitch / AudioSwitch）都靠它，Win7–Win11 都稳。
//!
//! 只切 `eConsole` 和 `eMultimedia`，**不动 `eCommunications`**：
//! 通信设备是开会时用的那一套，跟着切会让 Teams / 微信通话跑错设备。

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputDevice {
    /// 端点 ID，切换时原样传给系统。
    pub id: String,
    /// 给人看的名字，比如「扬声器 (Realtek(R) Audio)」。
    pub name: String,
    /// 是不是当前的默认输出。
    pub is_default: bool,
}

impl OutputDevice {
    /// 列表里显示的名字：默认的那个加个勾。
    pub fn label(&self) -> String {
        if self.is_default {
            format!("✓ {}", self.name)
        } else {
            self.name.clone()
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::OutputDevice;
    use std::ffi::c_void;
    use windows::core::{GUID, HRESULT, PCWSTR, PROPVARIANT, PWSTR};
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eConsole, eMultimedia, eRender, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE, ERole,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::core::IUnknown;

    /// `PKEY_Device_FriendlyName`，写成常量避免依赖 `Devices::Properties` 的导出名。
    const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    /// `CLSID_PolicyConfigClient`
    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    /// `IID_IPolicyConfig`
    const IID_POLICY_CONFIG: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);

    /// `IPolicyConfig` 的 vtable。只有 `SetDefaultEndpoint` 会用到，但前面
    /// 12 个方法必须原样占位，否则偏移对不上——这是手写 COM 最容易踩的坑。
    #[repr(C)]
    struct PolicyConfigVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_mix_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut *mut c_void) -> HRESULT,
        get_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut *mut c_void) -> HRESULT,
        reset_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
        set_device_format: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void, *mut c_void) -> HRESULT,
        get_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, i32, *mut i64, *mut i64) -> HRESULT,
        set_processing_period: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut i64) -> HRESULT,
        get_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
        set_share_mode: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
        get_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const PROPERTYKEY, *mut PROPVARIANT) -> HRESULT,
        set_property_value: unsafe extern "system" fn(*mut c_void, PCWSTR, *const PROPERTYKEY, *const PROPVARIANT) -> HRESULT,
        set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, ERole) -> HRESULT,
        set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    }

    #[repr(C)]
    struct PolicyConfig {
        vtbl: *const PolicyConfigVtbl,
    }

    thread_local! {
        /// 每个线程一个枚举器（COM 接口不能跨线程传）。
        static ENUMERATOR: Option<IMMDeviceEnumerator> = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()
        };
    }

    fn with_enumerator<T>(f: impl FnOnce(&IMMDeviceEnumerator) -> T) -> Option<T> {
        ENUMERATOR.with(|slot| slot.as_ref().map(f))
    }

    /// 端点的友好名。取不到就退回端点 ID 的最后一段，至少不是空字符串。
    unsafe fn friendly_name(device: &IMMDevice, id: &str) -> String {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return fallback_name(id);
        };
        let Ok(value) = store.GetValue(&PKEY_FRIENDLY_NAME) else {
            return fallback_name(id);
        };
        let text = value.to_string();
        if text.trim().is_empty() {
            fallback_name(id)
        } else {
            text
        }
    }

    fn fallback_name(id: &str) -> String {
        id.rsplit('.').next().unwrap_or("音频设备").to_string()
    }

    unsafe fn device_id(device: &IMMDevice) -> Option<String> {
        let raw: PWSTR = device.GetId().ok()?;
        let text = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const c_void));
        text
    }

    pub fn devices() -> Vec<OutputDevice> {
        with_enumerator(|enumerator| unsafe {
            let default_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|device| device_id(&device));
            let mut list = Vec::new();
            let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
                return list;
            };
            for index in 0..collection.GetCount().unwrap_or(0) {
                let Ok(device) = collection.Item(index) else { continue };
                let Some(id) = device_id(&device) else { continue };
                let name = friendly_name(&device, &id);
                list.push(OutputDevice {
                    is_default: default_id.as_deref() == Some(id.as_str()),
                    id,
                    name,
                });
            }
            list
        })
        .unwrap_or_default()
    }

    /// 把 `id` 设为默认输出。成功返回 true。
    pub fn set_default(id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(unknown): Result<IUnknown, _> = CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else {
                return false;
            };
            // CLSID_PolicyConfigClient 就是 IPolicyConfig，直接按它的 vtable 调。
            // IUnknown 是 repr(transparent) 的裸指针，transmute 出来即可。
            let config = std::mem::transmute::<IUnknown, *mut PolicyConfig>(unknown);
            if config.is_null() {
                return false;
            }
            let vtbl = (*config).vtbl;
            let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            let set = (*vtbl).set_default_endpoint;
            let mut ok = true;
            // 默认输出要同时设「控制台」和「多媒体」两个角色；通信设备不动。
            for role in [eConsole, eMultimedia] {
                if set(config as *mut c_void, PCWSTR(wide.as_ptr()), role).is_err() {
                    ok = false;
                }
            }
            ((*vtbl).release)(config as *mut c_void);
            ok
        }
    }
}

#[cfg(windows)]
pub use platform::{devices, set_default};

/// 枚举设备要 10–30 ms，设置页每帧调会卡。缓存 2 秒——设备热插拔也能在
/// 两秒内反映出来。
static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<OutputDevice>)>> = std::sync::Mutex::new(None);

pub fn devices_cached() -> Vec<OutputDevice> {
    use std::time::{Duration, Instant};
    let Ok(mut slot) = CACHE.lock() else { return devices() };
    if let Some((at, list)) = slot.as_ref() {
        if at.elapsed() < Duration::from_secs(2) {
            return list.clone();
        }
    }
    let list = devices();
    *slot = Some((Instant::now(), list.clone()));
    list
}

/// 切换设备后立刻让缓存失效：否则接下来两秒里 `is_default` 还是旧的，
/// 面板会显示错误的勾选。
pub fn invalidate_cache() {
    if let Ok(mut slot) = CACHE.lock() {
        *slot = None;
    }
}

#[cfg(not(windows))]
pub fn devices() -> Vec<OutputDevice> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn set_default(_id: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_marks_the_default_device() {
        let device = OutputDevice { id: "a".into(), name: "扬声器".into(), is_default: true };
        assert_eq!(device.label(), "✓ 扬声器");
        let other = OutputDevice { id: "b".into(), name: "耳机".into(), is_default: false };
        assert_eq!(other.label(), "耳机");
    }

    #[test]
    fn empty_id_is_rejected() {
        assert!(!set_default(""));
    }

    /// 本机至少有一个可用的播放设备，而且能读出名字和「默认」标记。
    #[test]
    fn devices_lists_active_outputs_with_names() {
        let list = devices();
        // CI 的 Windows runner 没有音频输出设备，这时只验证不崩溃。
        if list.is_empty() { return; }
        assert!(!list.is_empty(), "至少应该枚举到一个播放设备");
        assert!(list.iter().any(|device| device.is_default), "必须有一个默认输出");
        assert!(list.iter().all(|device| !device.name.is_empty()), "每个设备都要有名字");
        assert!(list.iter().all(|device| !device.id.is_empty()), "每个设备都要有端点 ID");
    }

    /// 缓存两秒内应返回同样的内容。
    #[test]
    fn cached_devices_are_stable_within_the_ttl() {
        let first = devices_cached();
        let second = devices_cached();
        assert_eq!(first, second);
    }

    /// 把「当前默认设备」再设一次——不改变系统状态，但能验证
    /// IPolicyConfig 的 vtable 偏移是对的（错的话会崩或返回失败）。
    #[test]
    fn setting_the_current_default_succeeds() {
        let list = devices();
        let Some(default) = list.iter().find(|device| device.is_default) else {
            return;
        };
        assert!(set_default(&default.id), "重复设置当前默认设备应该成功");
    }
}
