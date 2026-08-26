use vorssaint_module_api::ModuleError;
use windows::core::PCWSTR;
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
};

const CPU_COUNTER_PATH: &str = "\\Processor(_Total)\\% Processor Time";

/// A PDH query + counter for total CPU usage. `% Processor Time` is a
/// rate counter: it only reports a meaningful value from the second sample
/// onward, so `open()` takes one throwaway sample immediately to prime the
/// baseline that the first real `sample()` measures its delta against.
pub struct PdhCpuQuery {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
}

impl PdhCpuQuery {
    pub unsafe fn open() -> Result<Self, ModuleError> {
        let mut query = PDH_HQUERY::default();
        let status = PdhOpenQueryW(PCWSTR::null(), 0, &mut query);
        if status != 0 {
            return Err(ModuleError(format!("PdhOpenQueryW failed: 0x{status:08X}")));
        }

        let path: Vec<u16> = CPU_COUNTER_PATH
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut counter = PDH_HCOUNTER::default();
        let status = PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter);
        if status != 0 {
            let _ = PdhCloseQuery(query);
            return Err(ModuleError(format!(
                "PdhAddEnglishCounterW failed: 0x{status:08X}"
            )));
        }

        PdhCollectQueryData(query);

        Ok(Self { query, counter })
    }

    pub unsafe fn sample(&self) -> Result<f32, ModuleError> {
        let status = PdhCollectQueryData(self.query);
        if status != 0 {
            return Err(ModuleError(format!(
                "PdhCollectQueryData failed: 0x{status:08X}"
            )));
        }

        let mut value = PDH_FMT_COUNTERVALUE::default();
        let status = PdhGetFormattedCounterValue(self.counter, PDH_FMT_DOUBLE, None, &mut value);
        if status != 0 {
            return Err(ModuleError(format!(
                "PdhGetFormattedCounterValue failed: 0x{status:08X}"
            )));
        }

        Ok(crate::stats::clamp_percent(value.Anonymous.doubleValue))
    }
}

impl Drop for PdhCpuQuery {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}
