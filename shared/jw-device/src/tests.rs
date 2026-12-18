use super::*;
use serde_json::json;

#[test]
fn a_choice_is_one_of_three_words() {
    for c in Choice::ALL {
        assert_eq!(c.to_string().parse::<Choice>(), Ok(c));
    }
    assert_eq!(Choice::default(), Choice::Auto);
    let e = "GPU".parse::<Choice>().unwrap_err();
    assert!(e.contains("auto, cpu or gpu"), "{e}");
    assert!("metal".parse::<Choice>().is_err());
}

#[test]
fn cpu_never_looks_for_a_gpu() {
    match pollster::block_on(Choice::Cpu.pick()) {
        Ok(Pick::Cpu(why)) => assert_eq!(why, "asked for"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn auto_goes_on_on_the_cpu_after_a_gpu_failure_and_gpu_does_not() {
    assert_eq!(
        Choice::Auto.fall_back("device lost"),
        Ok("the GPU failed: device lost".into())
    );
    assert_eq!(
        Choice::Gpu.fall_back("device lost"),
        Err("the GPU failed: device lost".into())
    );
}

#[test]
fn a_software_stand_in_is_no_gpu() {
    let e = usable(wgpu::DeviceType::Cpu, "llvmpipe (LLVM 19.1.7, 256 bits)").unwrap_err();
    assert!(e.contains("llvmpipe") && e.contains("software"), "{e}");
    for kind in [
        wgpu::DeviceType::DiscreteGpu,
        wgpu::DeviceType::IntegratedGpu,
        wgpu::DeviceType::VirtualGpu,
        // what a browser's real adapter is reported as
        wgpu::DeviceType::Other,
    ] {
        assert_eq!(usable(kind, "a card"), Ok(()));
    }
}

/// On a machine with a GPU this finds it; on one without (CI) it says why. Either way auto runs and gpu agrees.
#[test]
fn the_gpu_here_is_a_real_one_or_none() {
    match pollster::block_on(gpu()) {
        Ok(adapter) => {
            let info = adapter.get_info();
            assert_ne!(info.device_type, wgpu::DeviceType::Cpu);
            assert!(matches!(Ran::gpu(&info), Ran::Gpu { .. }));
            assert!(matches!(
                pollster::block_on(Choice::Auto.pick()),
                Ok(Pick::Gpu(_))
            ));
            eprintln!("GPU here: {}", Ran::gpu(&info));
        }
        Err(why) => {
            assert!(!why.is_empty());
            assert!(matches!(
                pollster::block_on(Choice::Auto.pick()),
                Ok(Pick::Cpu(_))
            ));
            assert!(pollster::block_on(Choice::Gpu.pick()).is_err());
            eprintln!("no GPU here: {why}");
        }
    }
}

#[test]
fn the_report_reads_the_same_everywhere() {
    let gpu = Ran::Gpu {
        name: "Apple M2 Max".into(),
        api: "metal".into(),
    };
    assert_eq!(
        serde_json::to_value(&gpu).unwrap(),
        json!({"kind": "gpu", "name": "Apple M2 Max", "api": "metal"})
    );
    assert_eq!(gpu.to_string(), "GPU: Apple M2 Max (metal)");
    let cpu = Ran::cpu(12, "asked for");
    assert_eq!(
        serde_json::to_value(&cpu).unwrap(),
        json!({"kind": "cpu", "threads": 12, "why": "asked for"})
    );
    assert_eq!(cpu.to_string(), "CPU: 12 threads (asked for)");
    assert_eq!(Ran::cpu(1, "x").to_string(), "CPU: 1 thread (x)");
}

#[cfg(feature = "cli")]
#[test]
fn the_flag_goes_before_or_after_the_subcommand() {
    use clap::{Parser, Subcommand};
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        device: cli::Device,
        #[command(subcommand)]
        command: Command,
    }
    #[derive(Subcommand)]
    enum Command {
        Run,
    }
    let device = |args: &[&str]| Cli::try_parse_from(args).map(|c| c.device.device);
    assert_eq!(device(&["t", "run"]).unwrap(), Choice::Auto);
    assert_eq!(
        device(&["t", "--device", "cpu", "run"]).unwrap(),
        Choice::Cpu
    );
    assert_eq!(
        device(&["t", "run", "--device", "gpu"]).unwrap(),
        Choice::Gpu
    );
    assert!(device(&["t", "run", "--device", "tpu"]).is_err());
    let Command::Run = Cli::try_parse_from(["t", "run"]).unwrap().command;
}
