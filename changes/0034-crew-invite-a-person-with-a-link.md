---
section: Added
areas: crew, desktop, mobile, cli, security, site
---
**Crew: invite a person with a link.** The owner invites someone as Operator or Viewer (24 hours by default, 7 days at most, single use) from Desktop, the phone or `atlas crew invite <server> --role operator --name Luan --expires 24h --json`, and shares a link, a QR code, a short code or a ready message. The person opens `atlas://crew/join` (or the join page), sees the server, the role and what it can and cannot do, chooses a name and joins over iroh with no SSH, on Desktop or Atlas Mobile; expired, used, revoked or locked invites say which. The owner is told when someone joins, and the audit records it.
Try: Open the settings of a crew server, choose People and press Invite someone. <!-- show: server-people -->
