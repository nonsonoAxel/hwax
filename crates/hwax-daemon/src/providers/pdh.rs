use super::{from_pwstr, wide};
use anyhow::{ensure, Result};
use std::ptr::{null, null_mut};
use windows_sys::Win32::System::Performance::*;

const PDH_FMT_NOCAP100: u32 = 0x8000;
const FMT: u32 = PDH_FMT_DOUBLE | PDH_FMT_NOCAP100;

fn valid(status: u32) -> bool {
    status == PDH_CSTATUS_VALID_DATA || status == PDH_CSTATUS_NEW_DATA
}

pub struct Query(PDH_HQUERY);

impl Query {
    pub fn open() -> Result<Self> {
        let mut q = null_mut();
        let s = unsafe { PdhOpenQueryW(null(), 0, &mut q) };
        ensure!(s == 0, "PdhOpenQueryW failed: 0x{s:08X}");
        Ok(Query(q))
    }

    /// English counter path, independent of the OS display language.
    pub fn add(&self, path: &str) -> Result<Counter> {
        let w = wide(path);
        let mut c = null_mut();
        let s = unsafe { PdhAddEnglishCounterW(self.0, w.as_ptr(), 0, &mut c) };
        ensure!(s == 0, "PdhAddEnglishCounterW({path}) failed: 0x{s:08X}");
        Ok(Counter(c))
    }

    pub fn collect(&self) -> bool {
        unsafe { PdhCollectQueryData(self.0) == 0 }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

impl Counter {
    pub fn value(self) -> Option<f64> {
        let mut v: PDH_FMT_COUNTERVALUE = unsafe { std::mem::zeroed() };
        let s = unsafe { PdhGetFormattedCounterValue(self.0, FMT, null_mut(), &mut v) };
        (s == 0 && valid(v.CStatus)).then_some(unsafe { v.Anonymous.doubleValue })
    }

    /// Wildcard counter instances: (instance name, value if valid).
    pub fn array(self) -> Vec<(String, Option<f64>)> {
        let (buf, count) = fetch::<PDH_FMT_COUNTERVALUE_ITEM_W>(|s, c, p| unsafe {
            PdhGetFormattedCounterArrayW(self.0, FMT, s, c, p)
        });
        items::<PDH_FMT_COUNTERVALUE_ITEM_W>(&buf, count)
            .iter()
            .map(|i| {
                let v = valid(i.FmtValue.CStatus).then_some(unsafe { i.FmtValue.Anonymous.doubleValue });
                (unsafe { from_pwstr(i.szName) }, v)
            })
            .collect()
    }

    /// Wildcard instance names; works after a single collect, unlike formatted rate counters.
    pub fn instances(self) -> Vec<String> {
        let (buf, count) =
            fetch::<PDH_RAW_COUNTER_ITEM_W>(|s, c, p| unsafe { PdhGetRawCounterArrayW(self.0, s, c, p) });
        items::<PDH_RAW_COUNTER_ITEM_W>(&buf, count).iter().map(|i| unsafe { from_pwstr(i.szName) }).collect()
    }
}

/// Two-call PDH array pattern; buffer is u64-backed for item alignment.
fn fetch<T>(call: impl Fn(*mut u32, *mut u32, *mut T) -> u32) -> (Vec<u64>, usize) {
    let (mut size, mut count) = (0u32, 0u32);
    if call(&mut size, &mut count, null_mut()) != PDH_MORE_DATA || size == 0 {
        return (Vec::new(), 0);
    }
    let mut buf = vec![0u64; (size as usize).div_ceil(8)];
    if call(&mut size, &mut count, buf.as_mut_ptr().cast()) != 0 {
        return (Vec::new(), 0);
    }
    let count = count as usize;
    if count * size_of::<T>() > buf.len() * 8 {
        return (Vec::new(), 0);
    }
    (buf, count)
}

fn items<T>(buf: &[u64], count: usize) -> &[T] {
    if count == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<T>(), count) }
}
