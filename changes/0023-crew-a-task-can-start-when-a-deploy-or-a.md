---
section: Added
areas: crew, desktop, mobile
---
**Crew: a task can start when a deploy or a workflow finishes.** The GitHub events `workflow_run` and `deployment_status` start a task when a workflow run ends (by default with `success`) or a deployment succeeds, so a crewmate can check that what it fixed is gone and tell the reporter. Add them in the automation editor of the desktop and the phone (**Workflow finished**, **Deploy finished**), or with `crewmate_triggers_set`. Narrow them with `filters` (`workflow`: the name or the file such as `deploy.yml`, `head_branch`, `conclusion`, `environment`, `state`). The task carries the run or deployment, the commit and the pull requests that hold it, and starts once per run id, by webhook and by poll (a new GitHub App also subscribes to deployment statuses and asks Deployments read-only).
Try: Add an automation to a crewmate with the GitHub event Workflow finished, add the rule Workflow is one of deploy.yml, then let that workflow succeed: the crewmate starts a task by itself.
