/** The colours and drawings a folder may have: the ones hostd knows (`folders.rs`). */
import { BookOpen, Bug, FlaskConical, Folder, Heart, Rocket, Star, Zap } from "@lucide/svelte";
import { m } from "#lib/i18n/m.ts";

export const colors = [
	{ id: "gray", css: "var(--ca-text-secondary)", label: () => m.folders_color_gray() },
	{ id: "red", css: "oklch(0.66 0.19 25)", label: () => m.folders_color_red() },
	{ id: "orange", css: "oklch(0.72 0.17 55)", label: () => m.folders_color_orange() },
	{ id: "yellow", css: "oklch(0.75 0.15 90)", label: () => m.folders_color_yellow() },
	{ id: "green", css: "oklch(0.68 0.15 150)", label: () => m.folders_color_green() },
	{ id: "blue", css: "oklch(0.66 0.15 250)", label: () => m.folders_color_blue() },
	{ id: "purple", css: "oklch(0.64 0.18 305)", label: () => m.folders_color_purple() },
] as const;

export const icons = [
	{ id: "folder", icon: Folder, label: () => m.folders_drawing_folder() },
	{ id: "star", icon: Star, label: () => m.folders_drawing_star() },
	{ id: "bug", icon: Bug, label: () => m.folders_drawing_bug() },
	{ id: "rocket", icon: Rocket, label: () => m.folders_drawing_rocket() },
	{ id: "flask", icon: FlaskConical, label: () => m.folders_drawing_flask() },
	{ id: "book", icon: BookOpen, label: () => m.folders_drawing_book() },
	{ id: "bolt", icon: Zap, label: () => m.folders_drawing_bolt() },
	{ id: "heart", icon: Heart, label: () => m.folders_drawing_heart() },
] as const;

export const colorOf = (id: string | undefined) => colors.find((c) => c.id === id)?.css;
export const iconOf = (id: string | undefined) => icons.find((i) => i.id === id)?.icon;
