/** "Open atlas.yaml at line N": the asker writes, the config editor of that project reads and clears it. */
export const configSeek = $state<{ value: { project: string; line: number } | null }>({ value: null });
