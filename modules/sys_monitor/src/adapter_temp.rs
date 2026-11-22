//! GPU temperature from Windows itself, for any vendor (AMD, Intel, NVIDIA):
//! the WDDM adapter performance data behind Task Manager's "GPU
//! temperature". Needs Windows 10 2004+ and a driver that reports it; where
//! it doesn't, the poller falls back to NVML (NVIDIA only).

use windows::Wdk::Graphics::Direct3D::{
    D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo, D3DKMT_ADAPTERINFO,
    D3DKMT_ADAPTER_PERFDATA, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_QUERYADAPTERINFO,
    KMTQAITYPE_ADAPTERPERFDATA,
};

/// WDDM reports tenths of a degree, and 0 when the driver has no reading
/// (integrated GPUs, Microsoft Basic Render, older drivers).
pub fn celsius_from_deci(raw: u32) -> Option<f32> {
    (raw != 0).then(|| raw as f32 / 10.0)
}

/// Every graphics adapter, opened once for the poller's lifetime and closed
/// on drop.
pub struct AdapterTemps {
    handles: Vec<u32>,
}

impl AdapterTemps {
    pub fn open() -> Self {
        let handles = unsafe {
            let mut list = D3DKMT_ENUMADAPTERS2::default();
            // First call (no buffer) returns the count, the second fills it.
            if D3DKMTEnumAdapters2(&mut list).is_err() || list.NumAdapters == 0 {
                Vec::new()
            } else {
                let mut adapters = vec![D3DKMT_ADAPTERINFO::default(); list.NumAdapters as usize];
                list.pAdapters = adapters.as_mut_ptr();
                if D3DKMTEnumAdapters2(&mut list).is_err() {
                    Vec::new()
                } else {
                    adapters.truncate(list.NumAdapters as usize);
                    adapters.iter().map(|a| a.hAdapter).collect()
                }
            }
        };
        Self { handles }
    }

    /// The hottest adapter that reports a temperature. On a laptop that is
    /// the discrete GPU: integrated ones report none.
    pub fn read(&self) -> Option<f32> {
        self.handles
            .iter()
            .filter_map(|&adapter| unsafe { query(adapter) })
            .reduce(f32::max)
    }
}

unsafe fn query(adapter: u32) -> Option<f32> {
    // PhysicalAdapterIndex 0 (the default) is the input: the first GPU
    // behind this adapter, which is the only one outside linked SLI/CrossFire.
    let mut perf = D3DKMT_ADAPTER_PERFDATA::default();
    let mut info = D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter,
        Type: KMTQAITYPE_ADAPTERPERFDATA,
        pPrivateDriverData: &mut perf as *mut _ as *mut core::ffi::c_void,
        PrivateDriverDataSize: std::mem::size_of::<D3DKMT_ADAPTER_PERFDATA>() as u32,
    };
    D3DKMTQueryAdapterInfo(&mut info).ok().ok()?;
    celsius_from_deci(perf.Temperature)
}

impl Drop for AdapterTemps {
    fn drop(&mut self) {
        for &adapter in &self.handles {
            unsafe {
                let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_means_the_driver_reports_no_temperature() {
        assert_eq!(celsius_from_deci(0), None);
        assert_eq!(celsius_from_deci(483), Some(48.3));
    }

    /// The only GPU on the dev machine is NVIDIA, so NVML is the reference
    /// that proves the units and the adapter pick; a Radeon reads the same way.
    #[test]
    fn agrees_with_nvml_on_an_nvidia_card() {
        let Some((_, nvml_c)) = crate::gpu::GpuSource::open().and_then(|g| g.sample()) else {
            return;
        };
        let windows_c = AdapterTemps::open()
            .read()
            .expect("Windows reports a temperature wherever NVML does");
        eprintln!("GPU temperature: Windows {windows_c} C, NVML {nvml_c} C");
        assert!((windows_c - nvml_c).abs() <= 5.0, "Windows {windows_c} vs NVML {nvml_c}");
    }
}
