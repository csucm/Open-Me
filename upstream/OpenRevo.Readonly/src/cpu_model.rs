//! Original CPU estimation and physical classification, single authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuVendor {
    Intel,
    Amd,
    Other,
}

pub fn estimate_package_power_w(usage:u32,current_mhz:u32,base_mhz:u32)->f32 {
        let is_amd = is_amd_cpu();
        let is_hx = is_desktop_replacement_hx();
        let usage = usage as f32;
        let cur_mhz = current_mhz as f32;
        let base_mhz = base_mhz.max(1000) as f32;

        let freq_ratio = (cur_mhz / base_mhz).clamp(0.6, 2.5);

        // Mobile APU/CPU Package power curve:
        // Idle (usage ~ 1-5%): ~5W - 8W
        // Full load turbo: 54W - 65W (APU / standard mobile), 82.5W (TDP base for 110W+ desktop-derived HX series)
        let base_idle = if is_amd { 5.5f32 } else { 8.0f32 };
        let max_tdp = if is_amd {
            if is_hx { 82.5f32 } else { 54.0f32 }
        } else {
            if is_hx { 95.0f32 } else { 65.0f32 }
        };

        let load_factor = (usage / 100.0).powf(1.15);
        let est_w = base_idle + (max_tdp - base_idle) * load_factor * (freq_ratio / 1.15).clamp(0.75, 1.35);

        (est_w * 10.0).round() / 10.0
}

pub fn get_cpu_vendor() -> CpuVendor {
    static VENDOR: std::sync::OnceLock<CpuVendor> = std::sync::OnceLock::new();
    *VENDOR.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        {
            use std::arch::x86_64::__cpuid;
            let res = __cpuid(0);
            let mut vendor_bytes = [0u8; 12];
            vendor_bytes[0..4].copy_from_slice(&res.ebx.to_le_bytes());
            vendor_bytes[4..8].copy_from_slice(&res.edx.to_le_bytes());
            vendor_bytes[8..12].copy_from_slice(&res.ecx.to_le_bytes());
            let vendor_str = String::from_utf8_lossy(&vendor_bytes);
            if vendor_str == "AuthenticAMD" {
                return CpuVendor::Amd;
            } else if vendor_str == "GenuineIntel" {
                return CpuVendor::Intel;
            }
        }
        CpuVendor::Other
    })
}

pub fn is_amd_cpu() -> bool {
    get_cpu_vendor() == CpuVendor::Amd
}

pub fn is_intel_cpu() -> bool {
    get_cpu_vendor() == CpuVendor::Intel
}

pub fn is_high_core_count_cpu() -> bool {
    static IS_HIGH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS_HIGH.get_or_init(|| {
        num_cpus() >= 20
    })
}

#[inline]
pub fn is_desktop_replacement_hx() -> bool {
    is_high_core_count_cpu()
}

pub fn num_cpus() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(24)
}
