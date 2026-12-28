/**
 * What a process has executed so far. Processor time is not a cost: macOS runs light work on slow cores at a low clock,
 * and the same page read 0.10 of a core in one run and 0.17 in the next. Instructions do not depend on the clock.
 */
import { dlopen, FFIType, ptr } from "bun:ffi";

const lib = dlopen("/usr/lib/libproc.dylib", {
	proc_pid_rusage: { args: [FFIType.i32, FFIType.i32, FFIType.ptr], returns: FFIType.i32 },
});
/** `rusage_info_v4` of <sys/resource.h>: a uuid of 16 bytes, then 64-bit counters. */
const V4 = 4;
const INSTRUCTIONS = 2 + 29;
const CYCLES = 2 + 30;

/** Millions of instructions and cycles of `pid` since it started; undefined when it is gone. */
export function workOf(pid: number): { instructions: number; cycles: number } | undefined {
	const info = new BigUint64Array(64);
	if (lib.symbols.proc_pid_rusage!(pid, V4, ptr(info)) !== 0) return undefined;
	return { instructions: Number(info[INSTRUCTIONS]!) / 1e6, cycles: Number(info[CYCLES]!) / 1e6 };
}
