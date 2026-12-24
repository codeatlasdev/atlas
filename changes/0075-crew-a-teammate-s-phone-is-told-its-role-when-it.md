---
section: Fixed
areas: crew, mobile
---
**Crew: a teammate's phone is told its role when it asks for something above it.** A paired phone of a member (viewer or operator) that sent a policy, secret or member change (`crew_policy_set`, `crewmate_secret_set`, `member_set`, and any other call no phone may make) was refused with "not available on mobile", which never named the role; hostd now checks the member's role first and replies `crew.member.forbidden {role, ability, needs}` on any device, and keeps "not available on mobile" for calls the role allows but a phone cannot make, and for the owner's phone. The phone app says it in words ("Your role on this crew is operator. To change the rules a crewmate works under you need the owner role.").
