//! NVIDIA board power in watts through NVAPI's undocumented client OC policy calls (layout from LibreHardwareMonitor PR #2594).
use std::ffi::c_void;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type QueryFn = unsafe extern "C" fn(u32) -> *const c_void;
type InitFn = unsafe extern "C" fn() -> i32;
type EnumFn = unsafe extern "C" fn(*mut [*mut c_void; 64], *mut u32) -> i32;
type BufFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;
type BusFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;

const INFO_STRIDE: usize = 10604;
const MEAS_STRIDE: usize = 14184;
const DOMAINS: usize = 256;
const BOARD_POWER: usize = 2;
const UNCAPPED: u32 = 1_001_000;
/// (info version, info size, info base, measurement version, measurement size, measurement base)
const MODES: [(u32, usize, usize, u32, usize, usize); 2] = [
    (0x000F_4BF4, 0x0005_4BF4, 1088, 0x000B_00B8, 0x000B_00B8, 4536),
    (0x002B_A030, 0x002B_A030, 1200, 0x004B_3850, 0x0049_3850, 4664),
];

fn field(b: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

pub struct BoardPower {
    meas: BufFn,
    gpu: *mut c_void,
    mode: usize,
    buf: Vec<u8>,
    pub limit_w: f64,
    pub bus: u32,
}

// SAFETY: the GPU handle is an opaque NVAPI token, used from one thread at a time.
unsafe impl Send for BoardPower {}

impl BoardPower {
    /// GPUs that expose board power; empty without an NVIDIA driver (nvapi64.dll only ships with it).
    pub fn probe() -> Vec<BoardPower> {
        // SAFETY: nvapi64.dll from System32; every pointer is checked before use and buffers are sized as the driver expects.
        unsafe {
            let dll =
                LoadLibraryExW(super::wide("nvapi64.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if dll.is_null() {
                return Vec::new();
            }
            let Some(q) = GetProcAddress(dll, c"nvapi_QueryInterface".as_ptr().cast()) else { return Vec::new() };
            let q: QueryFn = std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryFn>(q);
            let (init, enumg, info, meas, bus) =
                (q(0x0150_E828), q(0xE5AC_921F), q(0x67F3_1384), q(0x31B7_A4CD), q(0x1BE0_B8E5));
            if [init, enumg, info, meas, bus].iter().any(|p| p.is_null()) {
                return Vec::new();
            }
            let init = std::mem::transmute::<*const c_void, InitFn>(init);
            let enumg = std::mem::transmute::<*const c_void, EnumFn>(enumg);
            let info = std::mem::transmute::<*const c_void, BufFn>(info);
            let meas = std::mem::transmute::<*const c_void, BufFn>(meas);
            let bus = std::mem::transmute::<*const c_void, BusFn>(bus);
            if init() != 0 {
                return Vec::new();
            }
            let (mut gpus, mut n) = ([std::ptr::null_mut(); 64], 0u32);
            if enumg(&mut gpus, &mut n) != 0 {
                return Vec::new();
            }
            gpus[..(n as usize).min(64)]
                .iter()
                .filter_map(|&g| {
                    let mut b = 0;
                    (bus(g, &mut b) == 0).then_some(())?;
                    Self::for_gpu(g, b, info, meas)
                })
                .collect()
        }
    }

    unsafe fn for_gpu(gpu: *mut c_void, bus: u32, info: BufFn, meas: BufFn) -> Option<BoardPower> {
        for (mode, &(iv, isz, ibase, _, msz, mbase)) in MODES.iter().enumerate() {
            let mut ib = vec![0u8; isz.max(ibase + INFO_STRIDE * DOMAINS)];
            ib[..4].copy_from_slice(&iv.to_le_bytes());
            ib[4..36].fill(0xFF);
            if info(gpu, ib.as_mut_ptr()) != 0 || ib[4 + BOARD_POWER / 8] & (1 << (BOARD_POWER % 8)) == 0 {
                continue;
            }
            let rec = ibase + INFO_STRIDE * BOARD_POWER;
            let max = field(&ib, rec + 20)? as u32;
            if max == 0 || max >= UNCAPPED || field(&ib, rec + 8)? != 0 {
                continue;
            }
            let mut bp = BoardPower {
                meas,
                gpu,
                mode,
                buf: vec![0u8; msz.max(mbase + MEAS_STRIDE * (BOARD_POWER + 1) + 16)],
                limit_w: f64::from(max) / 1000.0,
                bus,
            };
            if bp.read_raw().is_some_and(|(t, _)| Some(t) == field(&ib, rec)) {
                return Some(bp);
            }
        }
        None
    }

    fn read_raw(&mut self) -> Option<(i32, i32)> {
        let (_, _, _, mv, _, mbase) = MODES[self.mode];
        let used = mbase + MEAS_STRIDE * (BOARD_POWER + 1);
        self.buf[..used].fill(0);
        self.buf[..4].copy_from_slice(&mv.to_le_bytes());
        self.buf[4 + BOARD_POWER / 8] = 1 << (BOARD_POWER % 8);
        // SAFETY: buffer is at least the size the driver writes for this version.
        if unsafe { (self.meas)(self.gpu, self.buf.as_mut_ptr()) } != 0 {
            return None;
        }
        let rec = mbase + MEAS_STRIDE * BOARD_POWER;
        Some((field(&self.buf, rec)?, field(&self.buf, rec + 8)?))
    }

    /// Board power in watts.
    pub fn read(&mut self) -> Option<f64> {
        self.read_raw().map(|(_, mw)| f64::from(mw) / 1000.0).filter(|w| *w > 0.0)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "needs an NVIDIA GPU; prints board power next to nvidia-smi"]
    fn board_power_dump() {
        let mut g = super::BoardPower::probe();
        println!("gpus {}", g.len());
        for _ in 0..10 {
            for p in &mut g {
                let (w, lim, bus) = (p.read(), p.limit_w, p.bus);
                let smi = std::process::Command::new("nvidia-smi")
                    .args(["--query-gpu=power.draw.instant", "--format=csv,noheader"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
                println!("bus {bus} nvapi {w:?} W (limit {lim}) | smi {smi:?}");
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
}
