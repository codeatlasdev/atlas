/** What a finished task tells the owner as a system notification: nothing for a task that is still going, or that ended quiet. */
export function taskNotification(
	crewmateName: string,
	task: { state: string; result?: string; error?: string; outcome?: string },
): { title: string; body: string } | null {
	if (task.state !== "done" && task.state !== "failed") return null;
	// A quiet run (#690) had nothing to report: nobody is notified.
	if (task.outcome === "quiet") return null;
	const body =
		task.state === "done"
			? (task.result ?? "Task done").replace(/\s+/g, " ").slice(0, 120)
			: (task.error ?? "Task failed");
	return { title: `${crewmateName} · ${task.state}`, body };
}
