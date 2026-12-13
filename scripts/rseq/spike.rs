// Appended to small_pool.rs by build.sh. Linux x86-64, glibc >= 2.35.
use std::arch::asm;
use std::sync::Barrier;
use std::time::Instant;

unsafe extern "C" {
    static __rseq_size: u32;
    static __rseq_offset: isize;
}

const CPUS: usize = 256;
// Keep different CPUs on separate cache lines, even for adjacent rows.
#[repr(align(64))]
struct Slots([usize; OFFSETS[CLASSES]]);
static mut BINS: [Slots; CPUS] = [const { Slots([0; OFFSETS[CLASSES]]) }; CPUS];

#[derive(Clone, Copy)]
struct Cpu {
    area: *mut u8,
}

impl Cpu {
    fn new() -> Self {
        // SAFETY: glibc registers the area relative to each thread's FS base.
        unsafe {
            assert!(__rseq_size >= 20, "glibc rseq unavailable");
            let tp: *mut u8;
            asm!("mov {}, fs:[0]", out(reg) tp, options(readonly, nostack));
            Self {
                area: tp.wrapping_offset(__rseq_offset),
            }
        }
    }
}

// Read cpu_id *inside* the protected interval. Only the final count store
// publishes a push or removes a popped pointer. An aborted push can leave
// garbage above count. The retry must recompute every scratch register.
// Descriptors live for the process lifetime, so rseq_cs may stay installed.
macro_rules! sequence {
    ($cpu:expr, $class:expr, $($op:literal),+; $($args:tt)*) => {{
        let base = (&raw mut BINS).cast::<usize>().wrapping_add(OFFSETS[$class]);
        // SAFETY: only this CPU accesses the selected row until commit or
        // kernel abort. No Rust references to the rows exist during the run.
        unsafe {
            asm!(
                ".pushsection __rseq_cs, \"aw\"",
                ".balign 32",
                "2: .long 0, 0",
                ".quad 4f, 5f-4f, 7f",
                ".popsection",
                "3: lea rax, [rip + 2b]",
                "mov [{area} + 8], rax",
                "4: mov eax, [{area} + 4]",
                "cmp eax, {cpus}",
                "jae 8f",
                "imul rax, rax, {stride}",
                "add rax, {base}",
                "mov rcx, [rax]",
                $($op,)+
                "mov [rax], rcx",
                "5: jmp 9f",
                ".long 0x53053053",
                "7: lock inc qword ptr [rip + {aborts}]",
                "jmp 3b",
                "8: ud2",
                "9:",
                area = in(reg) $cpu.area, base = in(reg) base,
                cpus = const CPUS, stride = const size_of::<Slots>(),
                aborts = sym ABORTS,
                out("rax") _, out("rcx") _,
                $($args)*
            );
        }
    }};
}

static ABORTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

trait Stack: Copy {
    fn pop(self, class: usize) -> *mut u8;
    fn push(self, class: usize, block: *mut u8) -> bool;

    #[inline(always)]
    fn take(self, class: usize) -> *mut u8 {
        if refused() {
            return null_mut();
        }
        let p = self.pop(class);
        if p.is_null() { self.fill(class) } else { p }
    }

    fn give(self, class: usize, p: *mut u8) {
        if !self.push(class, p) {
            self.drain(class, p);
        }
    }

    #[cold]
    fn fill(self, class: usize) -> *mut u8 {
        let mut bin = Bin {
            head: null_mut(),
            count: 0,
        };
        let block = refill(&mut bin, class);
        while bin.count != 0 {
            let item = bin.pop();
            if !self.push(class, item) {
                bin.push(item);
                let count = bin.count;
                bin.give_back(&mut lock(), count);
                break;
            }
        }
        block
    }

    #[cold]
    fn drain(self, class: usize, block: *mut u8) {
        let mut bin = Bin {
            head: null_mut(),
            count: 0,
        };
        bin.push(block);
        while bin.count < LIMITS[class] / 2 {
            let item = self.pop(class);
            if item.is_null() {
                break;
            }
            bin.push(item);
        }
        let mut central = lock();
        central.trim(now_ms());
        let count = bin.count;
        bin.give_back(&mut central, count);
    }
}

impl Stack for Cpu {
    #[inline(always)]
    fn pop(self, class: usize) -> *mut u8 {
        let block;
        sequence!(self, class,
            "xor {block:e}, {block:e}", "test rcx, rcx", "jz 9f",
            "mov {block}, [rax + rcx*8]", "dec rcx";
            block = out(reg) block);
        block
    }

    #[inline(always)]
    fn push(self, class: usize, block: *mut u8) -> bool {
        let ok: usize;
        sequence!(self, class,
            "xor {ok:e}, {ok:e}", "cmp rcx, {limit}", "jae 9f",
            "inc rcx", "mov [rax + rcx*8], {block}", "inc {ok}";
            limit = in(reg) LIMITS[class], block = in(reg) block, ok = out(reg) ok);
        ok != 0
    }
}

// Match the CPU stack's representation but give each thread its own bins.
// Pack classes together so small limits do not reserve 1024 words each.
const OFFSETS: [usize; CLASSES + 1] = {
    let mut offsets = [0; CLASSES + 1];
    let mut i = 0;
    while i < CLASSES {
        offsets[i + 1] = offsets[i] + LIMITS[i] + 1;
        i += 1;
    }
    offsets
};
// Hoist thread-private storage lookup just as we hoist the glibc area
// lookup. No other thread can reach this worker's stack of free blocks.
#[derive(Clone, Copy)]
struct Local(*mut usize);
impl Stack for Local {
    fn pop(self, class: usize) -> *mut u8 {
        // SAFETY: count starts at zero and push respects the class limit.
        unsafe {
            let at = self.0.add(OFFSETS[class]);
            let n = at.read();
            if n == 0 {
                return null_mut();
            }
            at.write(n - 1);
            at.add(n).read() as *mut u8
        }
    }

    fn push(self, class: usize, block: *mut u8) -> bool {
        // SAFETY: each count has LIMITS[class] slots after it.
        unsafe {
            let at = self.0.add(OFFSETS[class]);
            let n = at.read();
            if n == LIMITS[class] {
                return false;
            }
            at.add(n + 1).write(block as usize);
            at.write(n + 1);
            true
        }
    }
}

fn rss() -> usize {
    let smaps = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap();
    smaps
        .lines()
        .find(|s| s.starts_with("Rss:"))
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

fn run<const MODE: usize>(threads: usize, batch: usize, rounds: usize) {
    let barrier = Barrier::new(threads + 1);
    std::thread::scope(|scope| {
        for id in 0..threads {
            let barrier = &barrier;
            scope.spawn(move || {
                let cpu = if MODE == 2 {
                    Cpu::new()
                } else {
                    Cpu { area: null_mut() }
                };
                let mut blocks = vec![null_mut::<u8>(); batch];
                barrier.wait();
                barrier.wait();
                let mut bins = if MODE == 1 {
                    Some(Box::new(Slots([0; OFFSETS[CLASSES]])))
                } else {
                    None
                };
                let local = Local(bins.as_mut().map_or(null_mut(), |b| b.0.as_mut_ptr()));
                for i in 0..rounds {
                    let class = i % CLASSES;
                    let stamp = ((id * rounds + i) * batch) as u64;
                    for (j, ptr) in blocks.iter_mut().enumerate() {
                        *ptr = match MODE {
                            2 => cpu.take(class),
                            1 => local.take(class),
                            _ => alloc(class),
                        };
                        assert!(!ptr.is_null());
                        // SAFETY: every class provides >=16 aligned bytes.
                        unsafe { ptr.cast::<u64>().write(stamp + j as u64) };
                    }
                    std::hint::black_box(&blocks);
                    for (j, &ptr) in blocks.iter().enumerate() {
                        // SAFETY: still owned until returned below.
                        unsafe { assert_eq!(ptr.cast::<u64>().read(), stamp + j as u64) };
                        match MODE {
                            2 => cpu.give(class, ptr),
                            1 => local.give(class, ptr),
                            _ => free(ptr, class),
                        }
                    }
                }
                barrier.wait();
                barrier.wait();
                if let Some(bins) = bins {
                    let mut central = lock();
                    for &offset in &OFFSETS[..CLASSES] {
                        for i in 1..=bins.0[offset] {
                            central.give(bins.0[offset + i] as *mut u8);
                        }
                    }
                }
            });
        }
        barrier.wait();
        let initial = rss();
        let start = Instant::now();
        barrier.wait();
        barrier.wait();
        let seconds = start.elapsed().as_secs_f64();
        let held = rss().saturating_sub(initial);
        barrier.wait();
        println!(
            "{threads},{batch},{rounds},{:.2},{held},{}",
            (threads * batch * rounds) as f64 / seconds / 1e6,
            ABORTS.load(Ordering::Relaxed)
        );
    });
    if MODE == 2 {
        // SAFETY: all workers have joined. Verify bounds, class and uniqueness
        // before returning every cached pointer to the central allocator.
        let mut seen = std::collections::HashSet::new();
        let mut central = lock();
        for (class, &limit) in LIMITS.iter().enumerate() {
            let rows = &raw mut BINS;
            for row in unsafe { &mut *rows } {
                let slots = &mut row.0[OFFSETS[class]..OFFSETS[class + 1]];
                assert!(slots[0] <= limit);
                for &addr in &slots[1..=slots[0]] {
                    assert!(seen.insert(addr));
                    let p = addr as *mut u8;
                    assert_eq!(unsafe { (*Slab::of(p)).class } as usize, class);
                    central.give(p);
                }
                slots[0] = 0;
            }
        }
        assert!(!seen.is_empty());
        assert!(central.partial.iter().all(|p| p.is_null()));
    }
}

fn main() {
    assert_eq!(class_of(Layout::new::<u64>()), Some(0));
    let args: Vec<_> = std::env::args().collect();
    let run = match args[1].as_str() {
        "tls" => run::<0>,
        "array" => run::<1>,
        "rseq" => {
            Cpu::new();
            run::<2>
        }
        _ => panic!("expected tls, array or rseq"),
    };
    run(
        args[2].parse().unwrap(),
        args[3].parse().unwrap(),
        args[4].parse().unwrap(),
    );
}
