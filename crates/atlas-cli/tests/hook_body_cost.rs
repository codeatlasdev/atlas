//! What a body the hook server accepts holds once it is parsed, measured with a counting allocator in the feature set of the
//! `atlas` binary (`serde_json/preserve_order`, which makes every `Value` and every object larger than the plain build's).
//! `atlas_host::agents::hook_server::parsed_cost` is what a call is charged for its body: this fails if a shape of body holds
//! more than that (#1153, review).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use atlas_host::agents::hook_server::parsed_cost;

/// Every allocation counts its size and a 16-byte allocator header (what malloc adds), so a shape of many small allocations
/// is counted as the heap sees it.
struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
const HEADER: usize = 16;

// SAFETY: forwards every call to the system allocator and only counts.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size() + HEADER, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size() + HEADER, Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        LIVE.fetch_add(new, Ordering::Relaxed);
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// The largest body a crewmate's call may send (`hook_server::MAX_BODY`).
const MAX_BODY: usize = 1024 * 1024;

/// `head`, then `item` repeated with commas until the body is `size` bytes, then `tail`.
fn repeated(head: &str, item: &str, tail: &str, size: usize) -> Vec<u8> {
    let mut s = String::from(head);
    while s.len() + item.len() + 1 + tail.len() <= size {
        s.push_str(item);
        s.push(',');
    }
    s.push_str(item);
    s.push_str(tail);
    s.into_bytes()
}

/// `n` items exactly.
fn counted(head: &str, item: &str, tail: &str, n: usize) -> Vec<u8> {
    let mut s = String::from(head);
    for i in 0..n {
        if i > 0 {
            s.push(',');
        }
        s.push_str(item);
    }
    s.push_str(tail);
    s.into_bytes()
}

fn shapes() -> Vec<(&'static str, Vec<u8>)> {
    let deep = |n: usize| format!("{}0{}", "[".repeat(n), "]".repeat(n)).into_bytes();
    let keys: String = {
        let mut s = String::from("{");
        let mut i = 0;
        while s.len() < MAX_BODY - 16 {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!("\"k{i}\":0"));
            i += 1;
        }
        s.push('}');
        s
    };
    vec![
        (
            "{\"pad\":[0,...]}",
            repeated("{\"pad\":[", "0", "]}", MAX_BODY),
        ),
        ("[[0],[0],...]", repeated("[", "[0]", "]", MAX_BODY)),
        ("[{\"\":0},...]", repeated("[", "{\"\":0}", "]", MAX_BODY)),
        ("[[[0]],...]", repeated("[", "[[0]]", "]", MAX_BODY)),
        (
            "[{\"\":[0]},...]",
            repeated("[", "{\"\":[0]}", "]", MAX_BODY),
        ),
        ("[[],[],...]", repeated("[", "[]", "]", MAX_BODY)),
        ("[{},{},...]", repeated("[", "{}", "]", MAX_BODY)),
        ("[true,...]", repeated("[", "true", "]", MAX_BODY)),
        ("[null,...]", repeated("[", "null", "]", MAX_BODY)),
        (
            "[0,...] 2^18+1 elements",
            counted("[", "0", "]", (1 << 18) + 1),
        ),
        ("[0,...] 2^19 elements", counted("[", "0", "]", 1 << 19)),
        (
            "{\"pad\":[0,...]} 2^17+1",
            counted("{\"pad\":[", "0", "]}", (1 << 17) + 1),
        ),
        (
            "[[0],...] 2^16+1 elements",
            counted("[", "[0]", "]", (1 << 16) + 1),
        ),
        ("{\"k0\":0,\"k1\":0,...}", keys.into_bytes()),
        ("[[0,0],...]", repeated("[", "[0,0]", "]", MAX_BODY)),
        ("[\"a\",\"a\",...]", repeated("[", "\"a\"", "]", MAX_BODY)),
        ("{\"a\":\"xxxx...\"}", {
            let mut s = String::from("{\"a\":\"");
            s.push_str(&"x".repeat(MAX_BODY - 10));
            s.push_str("\"}");
            s.into_bytes()
        }),
        ("127 levels deep + 0,0,...", {
            let mut s = "[".repeat(126);
            s.push_str(&"0,".repeat(MAX_BODY / 2 - 130));
            s.push('0');
            s.push_str(&"]".repeat(126));
            s.into_bytes()
        }),
        ("127 levels of [[0],...]", {
            let mut s = "[".repeat(100);
            s.push_str(std::str::from_utf8(&repeated("[", "[0]", "]", MAX_BODY - 300)).unwrap());
            s.push_str(&"]".repeat(100));
            s.into_bytes()
        }),
        ("deep 127", deep(127)),
    ]
}

/// The bytes a parsed value holds.
fn retained(body: &[u8]) -> usize {
    let before = LIVE.load(Ordering::Relaxed);
    let v: serde_json::Value = serde_json::from_slice(body).expect("a body that parses");
    let after = LIVE.load(Ordering::Relaxed);
    drop(v);
    after - before
}

// One test: the allocator counts the whole process.
#[test]
fn what_a_parsed_body_holds_never_exceeds_what_it_is_charged() {
    // The feature set is the binary's: with preserve_order an object is an index map.
    let o: serde_json::Value = serde_json::from_str("{\"b\":1,\"a\":2}").unwrap();
    assert_eq!(o.to_string(), "{\"b\":1,\"a\":2}", "preserve_order is off");
    let mut worst = 0f64;
    let mut table = String::new();
    for (name, body) in shapes() {
        let held = retained(&body);
        // The value, and the two clones a decision keeps (`Value::clone` allocates exact capacities).
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let before = LIVE.load(Ordering::Relaxed);
        let (c1, c2) = (v.clone(), v.clone());
        let cloned = LIVE.load(Ordering::Relaxed) - before;
        drop((c1, c2));
        drop(v);
        let all = held + cloned;
        let charged = parsed_cost(&body);
        let factor = all as f64 / body.len() as f64;
        worst = worst.max(factor);
        table.push_str(&format!(
            "{name:32} {:>8} B  parsed {:>6.1}x  with 2 clones {:>6.1}x  charged {:>6.1}x\n",
            body.len(),
            held as f64 / body.len() as f64,
            factor,
            charged as f64 / body.len() as f64,
        ));
        assert!(
            all <= charged,
            "{name}: holds {all} bytes with its copies, charged {charged}\n{table}"
        );
    }
    println!("{table}worst with copies: {worst:.1}x");
}
