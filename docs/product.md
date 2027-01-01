---
title: "What Atlas is"
description: "One place where people, agents and computers work on the same projects. The words, the rules, and the question every change answers."
---

# What Atlas is

Atlas is the open-source developer platform for teams of people and agents. A **project** is the centre: it is where people and autonomous agents share a goal, the work, what runs and what was learned, whatever computer each of them is on.

This page is the product's line. It is short on purpose and it decides: when a feature, a screen or a command does not fit here, the feature changes, not the page. [Architecture](architecture.md) says how the code is built; this page says what it is for.

## The words

One word for each thing, the same in the app, the phone, the CLI, the docs and the code. A new word needs a change to this table first.

| Word | What it is |
|---|---|
| **Project** | One goal shared by everybody in it. Usually one repository, sometimes several. |
| **Participant** | A person or a crewmate. Both can be named, given a task, talked to and seen at work. |
| **Crewmate** | An autonomous agent with a name, a memory and work of its own. It takes part in one project or in many. |
| **Computer** | Anything that runs Atlas: a laptop, a desktop, a server. A server is a computer that is always on. |
| **Agent** | One run of a coding agent: always for a participant, in a project, on a computer. |
| **Folder** | Chats and crewmates of a project that a person keeps together. It changes only how they are listed; a crew group is shown as one. |
| **Channel** | One conversation of a person with several agents of a project. |
| **Task** | One thing to get done, held by one participant. |
| **Message** | Words from a participant or an agent to another, about a project or a task. |

A worktree is a folder where an agent works. It is a detail of the agent, never the way to find it.

## The four parts of a project

| Part | It answers |
|---|---|
| **Work** | What is the goal, who does what now, what waits for me? |
| **Participants** | Who is here, on which computer, and what can they do? |
| **Environments** | What runs, where, since which version, and how do I change it? |
| **Knowledge** | How do we do things here, and what did we decide? |

## The rules

1. **Every change serves a part.** Say which of the four, and for whom: a person, a crewmate, or an agent. A change that serves none is not built, and an existing feature that serves none leaves.
2. **Local and autonomous work are one world.** What a person does on a laptop and what a crewmate does on a server appear in the same place, in the same list, with the same words. There is no second app inside the app.
3. **Where something runs is a choice, not another product.** A crewmate or an agent can live on this computer, another one or a server. The place is one field, never a separate path.
4. **One of each.** One list of what waits for you, one record of messages, one name for a project, one way to add something. A second one is a fault, even when both work.
5. **Join before you add.** A new part has to use what is there and be used by it. If a crewmate, the phone or the CLI cannot see it, it is not done.
6. **Depth before breadth.** One road that works to the end, with its empty, failed and offline states, is worth more than three that stop halfway. "Coming soon" is not a feature.
7. **What a person sees is true.** A state on the screen comes from what happened, never from a fixed list. When Atlas does not know, it says so.
8. **Bypass never asks.** In Bypass no action waits for permission. A question about a decision that belongs to a person is still welcome.
9. **Private until shared.** In a private project the team sees the work of that project. In a public one, a person's agents are theirs, and only what they publish is seen. When Atlas cannot tell, it is private.
10. **Your computers, your data.** No account and no central service of ours stands between participants.

## Before you build

Answer these in the issue or the pull request, in a sentence each:

- Which part of a project does it serve, and for whom?
- What does it join, and what does it replace or remove?
- How does a person, a crewmate and an agent each reach it?
- What does somebody see when it is empty, when it fails and when the other computer is off?
