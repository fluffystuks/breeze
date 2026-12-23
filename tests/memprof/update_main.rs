// Diagnostic entry point in a temporary copy only. No CLI, GUI or system startup.
fn main() {
    let paths = Paths {
        cfg_dir: env::var_os("MIHOMO_DIR").unwrap().into(),
        mihomo_bin: env::var_os("TEST_MIHOMO").unwrap().into(),
    };
    let mode = env::args().nth(1).unwrap();
    let loops: u32 = env::args().nth(2).unwrap().parse().unwrap();
    assert_eq!(
        system::core_switch::managed(&paths).unwrap(),
        core::Core::MeowZ
    );
    let start = std::time::Instant::now();
    for i in 1..=loops {
        match mode.as_str() {
            "on" => drop(config::prepare_meowz_start(&paths, false).unwrap()),
            "update" => assert_eq!(update_and_reload(&paths, None, None), 0),
            "tray" => std::thread::scope(|s| {
                s.spawn(|| config::try_update_and_reload(&paths, None, None))
                    .join()
                    .unwrap()
                    .unwrap()
            }),
            "error" => println!(
                "EXPECTED {}",
                config::try_update_and_reload(&paths, None, None).unwrap_err()
            ),
            _ => panic!(),
        }
        let mut usage = [0u64; 64];
        unsafe {
            // Darwin rusage_info_v4, including lifetime maximum physical footprint.
            extern "C" {
                fn proc_pid_rusage(pid: i32, flavor: i32, buf: *mut u64) -> i32;
            }
            assert_eq!(
                proc_pid_rusage(process::id() as i32, 4, usage.as_mut_ptr()),
                0
            );
            let mut child = std::mem::zeroed();
            assert_eq!(libc::getrusage(libc::RUSAGE_CHILDREN, &mut child), 0);
            println!(
                "SAMPLE {i} {} {} {} {}",
                start.elapsed().as_millis(),
                usage[9],
                usage[30],
                child.ru_maxrss
            );
        }
    }
    std::thread::sleep(std::time::Duration::from_secs(
        env::args().nth(3).unwrap().parse().unwrap(),
    ));
}
