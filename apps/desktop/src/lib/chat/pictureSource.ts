/** Owns: how the chat reaches a picture's bytes and its viewer: given by the place, read by every picture. */
import { getContext, setContext } from "svelte";
import type { PictureRef } from "./wire.ts";

export interface PictureSource {
	/**
	 * A URL of the picture (an object URL of the fetched bytes): the thumbnail the host made, or the whole file. A rejection
	 * says why there is none: `{state: "too_big" | "removed" | "denied"}`, anything else reads "could not load".
	 */
	load: (picture: PictureRef, size: "thumb" | "full") => Promise<string>;
	/**
	 * The bytes of the whole file, for copy, save and "use in my message": held by the place beside the URL. Never read
	 * back through `fetch`, which the packaged app's policy refuses for a `blob:` URL.
	 */
	read: (picture: PictureRef) => Promise<Blob>;
	/** Opens the viewer on it. */
	open: (picture: PictureRef) => void;
}

const KEY = Symbol("chat-pictures");

export const providePictures = (source: PictureSource) => setContext(KEY, source);
export const usePictures = () => getContext<PictureSource>(KEY);
