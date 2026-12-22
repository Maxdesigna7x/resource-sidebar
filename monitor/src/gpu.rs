use super::{command, files, number};
use libloading::Library;
use serde_json::{json, Value};
use std::ffi::{c_char, c_void};
type Device = *mut c_void;
#[repr(C)]
#[derive(Default)]
struct Mem {
    total: u64,
    free: u64,
    used: u64,
}
#[repr(C)]
#[derive(Default)]
struct Mem2 {
    version: u32,
    total: u64,
    reserved: u64,
    free: u64,
    used: u64,
}
type Handle = unsafe extern "C" fn(u32, *mut Device) -> i32;
type Init = unsafe extern "C" fn() -> i32;
type Name = unsafe extern "C" fn(Device, *mut c_char, u32) -> i32;
type Temp = unsafe extern "C" fn(Device, u32, *mut u32) -> i32;
type Util = unsafe extern "C" fn(Device, *mut [u32; 2]) -> i32;
type Memory = unsafe extern "C" fn(Device, *mut Mem) -> i32;
type Memory2 = unsafe extern "C" fn(Device, *mut Mem2) -> i32;
pub struct Nvidia {
    _lib: Library,
    device: Device,
    name: String,
    temp: Temp,
    util: Util,
    mem: Memory,
    mem2: Option<Memory2>,
    shutdown: Init,
}
impl Drop for Nvidia {
    fn drop(&mut self) {
        unsafe {
            (self.shutdown)();
        }
    }
}
impl Nvidia {
    pub fn open() -> Option<Self> {
        // NVML's C ABI. Function pointers remain valid while _lib is held.
        unsafe {
            let lib = Library::new("libnvidia-ml.so.1").ok()?;
            let init = *lib.get::<Init>(b"nvmlInit_v2").ok()?;
            let shutdown = *lib.get::<Init>(b"nvmlShutdown").ok()?;
            let handle = *lib.get::<Handle>(b"nvmlDeviceGetHandleByIndex_v2").ok()?;
            let name_fn = *lib.get::<Name>(b"nvmlDeviceGetName").ok()?;
            let temp = *lib.get::<Temp>(b"nvmlDeviceGetTemperature").ok()?;
            let util = *lib.get::<Util>(b"nvmlDeviceGetUtilizationRates").ok()?;
            let mem = *lib.get::<Memory>(b"nvmlDeviceGetMemoryInfo").ok()?;
            let mem2 = lib
                .get::<Memory2>(b"nvmlDeviceGetMemoryInfo_v2")
                .ok()
                .map(|s| *s);
            let mut device = std::ptr::null_mut();
            if init() != 0 {
                return None;
            }
            if handle(0, &mut device) != 0 || device.is_null() {
                shutdown();
                return None;
            }
            let mut buf = [0u8; 96];
            let name = if name_fn(device, buf.as_mut_ptr().cast(), 96) == 0 {
                String::from_utf8_lossy(buf.split(|x| *x == 0).next()?).into_owned()
            } else {
                "NVIDIA GPU".into()
            };
            Some(Self {
                _lib: lib,
                device,
                name,
                temp,
                util,
                mem,
                mem2,
                shutdown,
            })
        }
    }
    fn sample(&self) -> Option<Value> {
        let mut t = 0;
        let mut u = [0; 2];
        let mut m = Mem::default();
        let mut v = Mem2 {
            version: (2 << 24) | size_of::<Mem2>() as u32,
            ..Default::default()
        };
        unsafe {
            let temp = ((self.temp)(self.device, 0, &mut t) == 0).then_some(t);
            let load = ((self.util)(self.device, &mut u) == 0).then_some(u[0]);
            let ram = if self.mem2.is_some_and(|f| f(self.device, &mut v) == 0) {
                Some((v.used, v.total))
            } else if (self.mem)(self.device, &mut m) == 0 {
                Some((m.used, m.total))
            } else {
                None
            };
            if temp.is_none() && load.is_none() && ram.is_none() {
                return None;
            }
            Some(
                json!({"name":self.name,"usage":load,"temperature":temp,"used_mib":ram.map(|x|x.0.div_ceil(1048576)),"total_mib":ram.map(|x|x.1.div_ceil(1048576))}),
            )
        }
    }
}
pub fn sample(gpu: &Option<Nvidia>) -> Value {
    if let Some(v) = gpu.as_ref().and_then(Nvidia::sample) {
        return v;
    }
    if std::path::Path::new("/usr/bin/nvidia-smi").exists() {
        if let Some(s) = command(&[
            "1.5",
            "/usr/bin/nvidia-smi",
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu",
            "--format=csv,noheader,nounits",
        ]) {
            let v: Vec<_> = s
                .lines()
                .next()
                .unwrap_or("")
                .split(',')
                .map(str::trim)
                .collect();
            if v.len() == 5 {
                let n = |i: usize| v[i].parse::<f64>().ok();
                return json!({"name":v[0],"usage":n(1),"used_mib":n(2),"total_mib":n(3),"temperature":n(4)});
            }
        }
    }
    for dev in files("/sys/class/drm/card[0-9]*/device") {
        if !dev.join("gpu_busy_percent").exists() {
            continue;
        }
        let temp = files(&format!("{}/hwmon/hwmon*/temp1_input", dev.display())).find_map(number);
        let mib = |key: &str| number(dev.join(key)).map(|x| x as f64 / 1048576.);
        return json!({"name":"AMD GPU","usage":number(dev.join("gpu_busy_percent")),"temperature":temp.map(|x|x as f64/1000.),"used_mib":mib("mem_info_vram_used"),"total_mib":mib("mem_info_vram_total")});
    }
    json!({"name":"GPU","usage":null,"temperature":null,"used_mib":null,"total_mib":null})
}
