//! Local CPU worker. All inputs and outputs are local. The player can cancel this process
//! without interrupting the music or keeping the model in memory between songs.
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};
use string_audio::Stream;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const RATE: usize = 44100;
const N: usize = 343980;
const OVER: usize = 44100;
const STEP: usize = N - OVER;
const MODEL: &str = "48f8e84945579f8ab340e083339e9221e03785dbe733a52c388200b6d3ca779a";
const DLL: &str = "95366724919f4e95ecc60010912ed538ad9804b6683fbd0aad389749102834b9";

fn checked(file: &Path, hash: &str) -> Result<Vec<u8>> {
    let data = fs::read(file)?;
    if Sha256::digest(&data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        != hash
    {
        return Err("Isolator assets failed verification".into());
    }
    Ok(data)
}
fn separate(input: &Path, assets: &Path, work: &Path) -> Result<()> {
    let mut stream = Stream::open(input, RATE as u32)?;
    let estimate = stream.frames().unwrap_or_default() as usize;
    if estimate > RATE * 60 * 12 {
        return Err("Choose a song under 12 minutes".into());
    }
    let dll = assets.join("onnxruntime.dll");
    drop(checked(&dll, DLL)?);
    let model = checked(&assets.join("htdemucs_6s.onnx"), MODEL)?;
    let env = ort::init_from(&dll).map_err(|_| "Cannot load ONNX Runtime")?.with_name("string-isolator").build()?;
    let mut builder = Session::builder(&env)?
        .with_intra_threads(4)?
        .with_memory_pattern(false)?
        .with_prepacking(false)?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Disable)?
        .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])?
        .with_parallel_execution(false)?;
    let mut net = builder.commit_from_memory(&model)?;
    drop(model);
    let mut dest = BufWriter::with_capacity(512 * 1024, File::create_new(work.join("split.tmp"))?);
    dest.write_all(b"STR6PCM1")?;
    let mut hash = Sha256::new();
    let mut stereo = vec![0f32; 2 * N];
    let mut tail = vec![[0f32; 12]; OVER];
    let mut count = stream.read(&mut stereo)?;
    if count == 0 {
        return Err("No audio in this file".into());
    }
    let mut done = 0;
    loop {
        if done + count > RATE * 60 * 12 {
            return Err("Choose a song under 12 minutes".into());
        }
        let mut planar = vec![0f32; 2 * N];
        for i in 0..count {
            planar[i] = stereo[2 * i];
            planar[N + i] = stereo[2 * i + 1];
        }
        let input = Tensor::from_array(([1, 2, N], planar))?;
        let result = net.run(ort::inputs![input])?;
        let (shape, parts) = result[0].try_extract_tensor::<f32>()?;
        if &shape[..] != [1, 6, 2, N as i64] {
            return Err("Unexpected model output".into());
        }
        let mut bytes = Vec::with_capacity(STEP * 24);
        let last = count < N;
        let emit = if last { count } else { STEP };
        for i in 0..count {
            let mut frame: [f32; 12] = std::array::from_fn(|c| parts[c * N + i]);
            if done != 0 && i < OVER {
                let t = i as f32 / (OVER - 1) as f32;
                for (v, &old) in frame.iter_mut().zip(&tail[i]) {
                    *v = old + (*v - old) * t;
                }
            }
            if i >= emit {
                tail[i - emit] = frame;
                continue;
            }
            for v in frame {
                if !v.is_finite() {
                    return Err("Invalid model output".into());
                }
                bytes.extend_from_slice(&((v * 32768.).round() as i16).to_le_bytes());
            }
        }
        hash.update(&bytes);
        dest.write_all(&bytes)?;
        done += emit;
        fs::write(work.join("progress"), format!("{done} {estimate}"))?;
        if last {
            break;
        }
        stereo.copy_within(2 * STEP.., 0);
        count = OVER + stream.read(&mut stereo[2 * OVER..])?;
    }
    dest.write_all(&hash.finalize())?;
    dest.flush()?;
    println!(
        "{} stereo frames, {} segments, {}",
        done,
        done.div_ceil(STEP),
        "CPU"
    );
    Ok(())
}
#[cfg(windows)]
fn limit_resources() -> Result<()> {
    use windows::Win32::System::{JobObjects::*, Threading::*};
    // Apply the OS commit limit before even opening the model. Fail closed.
    unsafe {
        let job = CreateJobObjectW(None, None)?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = 3 * 1024 * 1024 * 1024;
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw const info).cast(),
            std::mem::size_of_val(&info) as u32,
        )?;
        AssignProcessToJobObject(job, GetCurrentProcess())?;
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS)?;
        // The process owns this single handle until exit.
    }
    Ok(())
}
fn main() {
    #[cfg(windows)]
    if let Err(e) = limit_resources() {
        eprintln!("Cannot establish memory limit: {e}");
        std::process::exit(1);
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() != 3 {
        std::process::exit(2);
    }
    // The parent holds the write end open. Do not keep processing after the
    // player exits, even if it cannot finish its regular cancellation path.
    if env::var_os("STRING_PARENT_PIPE").is_some() {
        std::thread::spawn(|| {
            use std::io::Read;
            let _ = std::io::stdin().read(&mut [0u8; 1]);
            std::process::exit(3);
        });
    }
    if let Err(e) = separate(
        Path::new(&args[0]),
        Path::new(&args[1]),
        Path::new(&args[2]),
    ) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
