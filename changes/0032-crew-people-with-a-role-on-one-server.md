---
section: Added
areas: crew, cli, mobile, security
---
**Crew: people with a role on one server.** A crew server can now have members besides its owner, each with a role: a viewer reads, an operator starts and cancels tasks and answers cards, and only the owner changes rules, budgets, secrets, Bypass, settings and members. Add them with `atlas crew members <server> add`, give each a paired phone with `assign`, and hostd decides every request by the role of the person behind the device, at once: lower a role or remove a member and their phone stops on the next request. A refusal names the role ("only the owner can manage secrets: your role on this crew is operator"). Tasks record who made them, the audit names the member who made a task or answered a card (and still verifies), and a pull request from a task several members steered gets a `Co-authored-by` trailer for each one who linked a GitHub account. A server with no member behaves exactly as before.
Try: Open the settings of a crew server, choose People and read what each role can do. <!-- show: server-people -->
