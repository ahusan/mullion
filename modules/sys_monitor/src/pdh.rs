use vorssaint_module_api::ModuleError;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhExpandWildCardPathW,
    PdhGetFormattedCounterValue, PdhOpenQueryW, PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE,
    PDH_HCOUNTER, PDH_HQUERY,
};

/// One PDH query holding every counter this module samples (CPU, disk,
/// network, ...). A single `collect()` per poll tick refreshes all of them
/// together, so rate counters (which need two samples to produce a value)
/// stay synchronized with each other.
pub struct PdhQuery {
    query: PDH_HQUERY,
}

impl PdhQuery {
    pub unsafe fn open() -> Result<Self, ModuleError> {
        let mut query = PDH_HQUERY::default();
        let status = PdhOpenQueryW(PCWSTR::null(), 0, &mut query);
        if status != 0 {
            return Err(ModuleError(format!("PdhOpenQueryW failed: 0x{status:08X}")));
        }
        Ok(Self { query })
    }

    /// Adds one counter for an exact (non-wildcarded) path. `None` rather
    /// than an error if the path doesn't resolve - some counters just don't
    /// exist on a given machine, which is a normal condition here, not a
    /// startup failure.
    pub unsafe fn add(&self, path: &str) -> Option<PDH_HCOUNTER> {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let mut counter = PDH_HCOUNTER::default();
        let status = PdhAddEnglishCounterW(self.query, PCWSTR(wide.as_ptr()), 0, &mut counter);
        if status != 0 {
            return None;
        }
        Some(counter)
    }

    /// Expands a wildcarded path (e.g. `\Network Interface(*)\Bytes
    /// Received/sec`) into one counter per instance present right now,
    /// keeping only instances whose name contains `name_filter` if given.
    /// Instances that appear later aren't picked up until the module
    /// restarts - acceptable for a first pass.
    pub unsafe fn add_wildcard(&self, pattern: &str, name_filter: Option<&str>) -> Vec<PDH_HCOUNTER> {
        let Some(paths) = expand_wildcard(pattern) else {
            return Vec::new();
        };
        paths
            .iter()
            .filter(|p| name_filter.map(|f| p.contains(f)).unwrap_or(true))
            .filter_map(|p| self.add(p))
            .collect()
    }

    pub unsafe fn collect(&self) {
        PdhCollectQueryData(self.query);
    }

    pub unsafe fn value(&self, counter: PDH_HCOUNTER) -> f64 {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let status = PdhGetFormattedCounterValue(counter, PDH_FMT_DOUBLE, None, &mut value);
        if status != 0 {
            return 0.0;
        }
        value.Anonymous.doubleValue
    }

    pub unsafe fn sum(&self, counters: &[PDH_HCOUNTER]) -> f64 {
        counters.iter().map(|&c| self.value(c)).sum()
    }
}

impl Drop for PdhQuery {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.query);
        }
    }
}

unsafe fn expand_wildcard(pattern: &str) -> Option<Vec<String>> {
    let wide: Vec<u16> = pattern.encode_utf16().chain(std::iter::once(0)).collect();

    let mut size: u32 = 0;
    let _ = PdhExpandWildCardPathW(PCWSTR::null(), PCWSTR(wide.as_ptr()), None, &mut size, 0);
    if size == 0 {
        return None;
    }

    let mut buffer = vec![0u16; size as usize];
    let status = PdhExpandWildCardPathW(
        PCWSTR::null(),
        PCWSTR(wide.as_ptr()),
        Some(PWSTR(buffer.as_mut_ptr())),
        &mut size,
        0,
    );
    if status != 0 {
        return None;
    }

    Some(
        buffer
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect(),
    )
}
