/** Dragging a chat or a crewmate onto a folder. The row's menu does the same without a pointer. */
const TYPE = "atlas/folder-item";

export const dragItem = (item: string) => (e: DragEvent) => e.dataTransfer?.setData(TYPE, item);

/** A place an item can be dropped on; `over` says when one is above it. */
export function dropItem(onitem: (item: string) => void, over: (on: boolean) => void) {
	return {
		ondragover: (e: DragEvent) => {
			if (!e.dataTransfer?.types.includes(TYPE)) return;
			e.preventDefault();
			over(true);
		},
		ondragleave: (e: DragEvent) => {
			const to = e.relatedTarget;
			if (!(to instanceof Node) || !(e.currentTarget as Node).contains(to)) over(false);
		},
		ondrop: (e: DragEvent) => {
			const item = e.dataTransfer?.getData(TYPE);
			over(false);
			if (!item) return;
			e.preventDefault();
			e.stopPropagation();
			onitem(item);
		},
	};
}
