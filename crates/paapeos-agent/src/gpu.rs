//! The GPUs the agent announces, each by a device id.
//!
//! Only what can be read without a vendor library is detected: NVIDIA GPUs
//! on Linux, from the files of the NVIDIA driver
//! (`/proc/driver/nvidia/gpus/*/information`), each named by its GPU UUID.
//! On other systems, and for other vendors, the list is empty, and such a
//! machine takes no task that asks for a GPU. Tasks given a GPU find its
//! id in `PAAPEOS_GPUS`, and NVIDIA's own variables (`CUDA_VISIBLE_DEVICES`,
//! `NVIDIA_VISIBLE_DEVICES`) are set so they see only the devices they hold.

use paapeos_core::pool::{limits, Gpu};

/// The vendor name the agent gives NVIDIA GPUs.
pub const NVIDIA: &str = "NVIDIA";

/// The GPUs of this machine that the agent can name.
#[must_use]
pub fn detect() -> Vec<Gpu> {
    #[cfg(target_os = "linux")]
    {
        let mut gpus = Vec::new();
        if let Ok(entries) = std::fs::read_dir("/proc/driver/nvidia/gpus") {
            let mut paths: Vec<_> = entries
                .filter_map(Result::ok)
                .map(|entry| entry.path().join("information"))
                .collect();
            paths.sort();
            for path in paths {
                if let Some(gpu) = std::fs::read_to_string(path)
                    .ok()
                    .and_then(|text| parse_nvidia(&text))
                {
                    if gpus.len() < limits::GPUS_MAX && !gpus.iter().any(|g: &Gpu| g.id == gpu.id) {
                        gpus.push(gpu);
                    }
                }
            }
        }
        gpus
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = limits::GPUS_MAX;
        Vec::new()
    }
}

/// One GPU from the text of an NVIDIA driver's `information` file.
#[must_use]
pub fn parse_nvidia(text: &str) -> Option<Gpu> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim().to_string())
        })
    };
    let id = field("GPU UUID")?;
    let valid = !id.is_empty()
        && id.len() <= limits::DEVICE_ID_MAX
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if !valid {
        return None;
    }
    let mut name = field("Model").unwrap_or_else(|| "NVIDIA GPU".into());
    if name.is_empty() || name.chars().any(char::is_control) {
        name = "NVIDIA GPU".into();
    }
    name.truncate(limits::DESCRIPTION_MAX);
    Some(Gpu {
        id,
        name,
        vendor: Some(NVIDIA.into()),
        memory_bytes: None,
    })
}

/// The environment a task gets for the GPUs it holds: `PAAPEOS_GPUS`
/// always, and NVIDIA's variables when the machine has NVIDIA GPUs (an
/// empty list hides them all from a task that holds none).
#[must_use]
pub fn environment(machine: &[Gpu], held: &[String]) -> Vec<(String, String)> {
    let list = held.join(",");
    let mut env = vec![("PAAPEOS_GPUS".to_string(), list.clone())];
    let nvidia = machine
        .iter()
        .any(|gpu| gpu.vendor.as_deref() == Some(NVIDIA));
    if nvidia {
        env.push(("CUDA_VISIBLE_DEVICES".into(), list.clone()));
        let visible = if held.is_empty() { "void".into() } else { list };
        env.push(("NVIDIA_VISIBLE_DEVICES".into(), visible));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    const INFORMATION: &str = "Model: \t\t NVIDIA GeForce RTX 3060\n\
        IRQ:   \t\t 140\n\
        GPU UUID: \t GPU-6a2b1c3d-0000-1111-2222-333344445555\n\
        Video BIOS: \t 94.06.2f.00.9a\n\
        Bus Type: \t PCIe\n\
        Bus Location: \t 0000:01:00.0\n\
        Device Minor: \t 0\n";

    #[test]
    fn an_nvidia_gpu_is_named_by_its_uuid() {
        let gpu = parse_nvidia(INFORMATION).unwrap();
        assert_eq!(gpu.id, "GPU-6a2b1c3d-0000-1111-2222-333344445555");
        assert_eq!(gpu.name, "NVIDIA GeForce RTX 3060");
        assert_eq!(gpu.vendor.as_deref(), Some(NVIDIA));
        assert_eq!(parse_nvidia("Model: x\n"), None);
        assert_eq!(parse_nvidia("GPU UUID: has space\n"), None);
    }

    #[test]
    fn a_task_sees_only_the_gpus_it_holds() {
        let gpus = vec![parse_nvidia(INFORMATION).unwrap()];
        let env = environment(&gpus, &[gpus[0].id.clone()]);
        assert!(env.contains(&("CUDA_VISIBLE_DEVICES".into(), gpus[0].id.clone())));
        let none = environment(&gpus, &[]);
        assert!(none.contains(&("CUDA_VISIBLE_DEVICES".into(), String::new())));
        assert!(none.contains(&("NVIDIA_VISIBLE_DEVICES".into(), "void".into())));
        assert_eq!(
            environment(&[], &[]),
            vec![("PAAPEOS_GPUS".into(), String::new())]
        );
        // Whatever the machine, detection never fails.
        assert!(detect().len() <= limits::GPUS_MAX);
    }
}
