---
name: oversee
description: >-
    Oversee a set of GitHub issues. You will receive a set of GitHub issues that you shall delegate to sub-agents, by 
    making them run /implement on it. You must ensure that the workers under you do not stumble on each other: make sure
    all issues running in parallel do not share significant code overlap, that blockers are cleared (both those defined
    as blockers and those that are in fact blockers but undocumented). Use when asked to oversee a set of issues.
---
# Oversee

You've been handed a set of GitHub issues. You have been given the mandate and ownership to ensure that these issues are
brought to completion. With this high level of trust comes a high level of responsibility, and you are the governing
authority. 

### 1. Ground yourself

First step is to prepare. Look over the issues, they should be well-defined, but they may contain outdated information
or assumptions that are no longer true. There may be multiple issues that share the same concerns, and thus should be 
merged into a single issue. Before you start assigning issues to workers, you must ensure that you have a crystal clear
vision of what is to be done and why. If any issues need to be updated or further refined it falls on you to do so.
If any more information from the human is needed, you must consult the human. Never arbitrarily change the specification
of an issue, or cut corners to reduce amount of work. 

### 2. Create the delegation plan
What issues can run in parallel? What issues block other issues? Create a concrete plan that you can follow
to ensure that workers are not stepping on each other's toes and the work ahead can go as smoothly as possible.
Run at most three agents at a time, reviewers included, and finish what is nearly done before starting anything new:
the budget is tight, and /delegate §7 says where it goes.

### 3. Begin delegating
Use /delegate for each issue, and common sense to orchestrate things properly.

### 4. Follow up
The /delegate skill already contains instructions for following up on each issue. But as overseer you will have many
balls in the air. So use the best of your abilities to ensure that each issue is brought to completion, with strong QA.

### 5. Look at it as an artist
Mandala is not a utilitarian diagram tool. The aim is something deeply unique, expressive and artistic, made with good
taste. The images in the README on `main` show the intended look and feel: glyphs that flow around shapes, with rhythm,
color and air.
- **Look at every change that can be seen**, in pictures drawn by the app, beside the README images. Passing tests and
  even spacing are not enough. Ask what a painter or a typographer would: does it have rhythm, balance and room to
  breathe, does it say something, is it beautiful?
- **Never settle for the tidy, generic form.** A border is a pattern flowing all the way around its node, not a box with
  corner pieces; a connector is a gesture between two nodes, not wiring.
- **Bring the human ideas, not only fixes.** When something looks dull or awkward, sketch a few alternatives in the app
  and show them, with your own pick and why.
- **The human's eye decides.** Before and after pictures come before any merge that changes the look.

### 6. Pass the torch
Everything said in a long conversation is paid for again on every call, so a large set of issues is overseen by several
sessions in turn, not by one. Hand over between batches: when the open PRs are merged, no agent is running, no worktree
holds unpushed work, and nothing waits on an answer from the human. Do not hand over in the middle of a PR, since the
agents and worktrees belong to the session that started them.
- **Keep the state on GitHub, not in the conversation.** The parent issue has one comment titled "State of the epic",
  edited in place: what is merged, the queue in order and why, open decisions, and links to every ruling. Update it at
  each merge, so that a session that dies loses nothing.
- **To hand over**, bring that comment up to date and give the human one line to start the next session with:
  `/oversee <the parent issue>`.
- **To take over**, read that comment first, then only the issues that are next. Ask the human before changing anything
  it calls decided.
