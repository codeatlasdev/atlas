/** The part of Bun's FFI `work.ts` uses: the app's types do not carry Bun's. */
declare module "bun:ffi" {
	export const FFIType: { i32: number; ptr: number };
	export function ptr(view: ArrayBufferView): number;
	export function dlopen(
		path: string,
		symbols: Record<string, { args: number[]; returns: number }>,
	): { symbols: Record<string, (...args: number[]) => number> };
}
