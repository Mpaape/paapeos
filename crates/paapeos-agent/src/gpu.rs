//! The GPUs the agent announces, each by a device id.
//!
//! Only what can be read without a vendor library is detected: NVIDIA GPUs
//! on Linux, from the files of the NVIDIA driver
//! (`/proc/driver/nvidia/gpus/*/information`), each named by its GPU UUID.
//! On other systems, and for other vendors, nothing is detected: the
//! operator declares the machine's GPUs on `join` (`--gpu
//! id=0,name=...,vendor=...,memory=24GiB`, see [`parse_declared`]), and
//! a declared GPU replaces a detected one of the same id. A machine with
//! none takes no task that asks for a GPU. Tasks given a GPU find its id in
//! `PAAPEOS_GPUS`, and NVIDIA's own variables (`CUDA_VISIBLE_DEVICES`,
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

/// The GPUs this machine announces: what was `detected`, with every
/// `declared` one replacing the detected one of its id, or added.
#[must_use]
pub fn with_declared(detected: Vec<Gpu>, declared: &[Gpu]) -> Vec<Gpu> {
    let mut gpus: Vec<Gpu> = detected
        .into_iter()
        .filter(|gpu| !declared.iter().any(|mine| mine.id == gpu.id))
        .collect();
    gpus.extend(declared.iter().cloned());
    gpus.truncate(limits::GPUS_MAX);
    gpus
}

/// A GPU declared on `join` as `id=ID[,name=TEXT][,vendor=TEXT][,memory=SIZE]`:
/// the id the agent gives tasks (`0` for the first device, or the stable id
/// the driver gives), its model, who made it, and its own memory in bytes
/// or with a `KiB`, `MiB`, `GiB` or `TiB` suffix.
///
/// # Errors
///
/// What is wrong with `spec`, in words.
pub fn parse_declared(spec: &str) -> Result<Gpu, String> {
    let mut gpu = Gpu {
        id: String::new(),
        name: String::new(),
        vendor: None,
        memory_bytes: None,
    };
    for part in spec
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let (key, value) = part
            .split_once('=')
            .ok_or_else(|| format!("\"{part}\" is not key=value"))?;
        let value = value.trim();
        match key.trim() {
            "id" => value.clone_into(&mut gpu.id),
            "name" => value.clone_into(&mut gpu.name),
            "vendor" => gpu.vendor = Some(value.to_string()).filter(|vendor| !vendor.is_empty()),
            "memory" => gpu.memory_bytes = Some(size(value)?),
            other => {
                return Err(format!(
                    "unknown key \"{other}\": id, name, vendor or memory"
                ))
            }
        }
    }
    let valid_id = !gpu.id.is_empty()
        && gpu.id.len() <= limits::DEVICE_ID_MAX
        && gpu
            .id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if !valid_id {
        return Err(format!(
            "id must be 1 to {} letters, digits, '-', '_', '.' or ':'",
            limits::DEVICE_ID_MAX
        ));
    }
    if gpu.name.is_empty() {
        gpu.name = format!("GPU {}", gpu.id);
    }
    let text_ok =
        |text: &str| text.len() <= limits::DESCRIPTION_MAX && !text.chars().any(char::is_control);
    if !text_ok(&gpu.name) || !gpu.vendor.as_deref().is_none_or(text_ok) {
        return Err(format!(
            "name and vendor are text of at most {} bytes",
            limits::DESCRIPTION_MAX
        ));
    }
    Ok(gpu)
}

/// A size in bytes, or with a binary suffix.
fn size(text: &str) -> Result<u64, String> {
    let units = [
        ("TiB", 1u64 << 40),
        ("GiB", 1 << 30),
        ("MiB", 1 << 20),
        ("KiB", 1 << 10),
    ];
    let (number, unit) = units
        .iter()
        .find_map(|(suffix, unit)| text.strip_suffix(suffix).map(|number| (number, *unit)))
        .unwrap_or((text, 1));
    number
        .trim()
        .parse::<u64>()
        .ok()
        .and_then(|number| number.checked_mul(unit))
        .ok_or_else(|| format!("memory \"{text}\" is not a size such as 24GiB"))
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
    let nvidia = machine.iter().any(|gpu| {
        gpu.vendor
            .as_deref()
            .is_some_and(|vendor| vendor.eq_ignore_ascii_case(NVIDIA))
    });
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
    fn a_gpu_is_declared_where_none_is_detected() {
        let gpu = parse_declared("id=0, name=Example GPU 16GB, vendor=amd, memory=16GiB").unwrap();
        assert_eq!(gpu.id, "0");
        assert_eq!(gpu.name, "Example GPU 16GB");
        assert_eq!(gpu.vendor.as_deref(), Some("amd"));
        assert_eq!(gpu.memory_bytes, Some(16 << 30));
        let bare = parse_declared("id=GPU-0001").unwrap();
        assert_eq!(bare.name, "GPU GPU-0001");
        assert_eq!(bare.memory_bytes, None);
        for wrong in [
            "",
            "name=x",
            "id=a b",
            "id=0,memory=lots",
            "id=0,colour=red",
            "id",
        ] {
            assert!(parse_declared(wrong).is_err(), "{wrong}");
        }
        // A declared GPU replaces the detected one of its id.
        let detected = vec![
            parse_declared("id=GPU-a,name=detected").unwrap(),
            parse_declared("id=GPU-b").unwrap(),
        ];
        let declared = [parse_declared("id=GPU-a,name=declared").unwrap(), gpu];
        let gpus = with_declared(detected, &declared);
        let names: Vec<&str> = gpus.iter().map(|gpu| gpu.name.as_str()).collect();
        assert_eq!(names, ["GPU GPU-b", "declared", "Example GPU 16GB"]);
    }

    #[test]
    fn a_declared_nvidia_gpu_gets_nvidias_variables_whatever_the_case() {
        let gpu = parse_declared("id=0,vendor=nvidia").unwrap();
        let env = environment(&[gpu], &["0".to_string()]);
        assert!(env.contains(&("CUDA_VISIBLE_DEVICES".to_string(), "0".to_string())));
    }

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
