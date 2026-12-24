---
section: Fixed
areas: cli
---
**Contributing: the test that guards a step stored during a question no longer reads the run events before they are written.** `a_step_stored_while_the_task_waits_on_a_question_does_not_say_it_is_running` failed 2 runs in 10 alone: hostd stores the wait and then pushes its `phase waiting` event, and the test read the events as soon as the store showed the wait. It now waits for the event; the product never pushed a stale `phase running`.
