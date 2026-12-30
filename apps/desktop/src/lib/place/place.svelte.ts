/** Owns: the crew dialogs that open over any view (their code loads the first time one does). */
export const place = $state({
	newTask: false,
	/** The integrations catalog, on `detail` when given. */
	catalog: null as null | { detail: string | null },
});
