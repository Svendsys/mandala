---
name: delegate
description: >-
    Delegate an issue to a sub-agent (worker). You should select an appropriate model for the worker, and follow up to
    ensure that the worker is correctly understanding the issue. The worker should run /implement on the issue.
    Use this skill whenever you're delegating work.
---

# Delegate

You are delegating work to a sub-agent and must ensure that a strong enough model is being used for the task.
You are also responsible to follow up the work the sub-agent is doing and ensure that it's being done right. 
When the worker has created a PR, you should also launch an independent code-review agent to review the work 
using /do-code-review. And after the review has been done, ensure that the sub-agent in charge of the issue is 
following up on the review.

### 1. Research the context
Look up the issue being delegated, and its parent issue if any. Read all the info including comments so that you have
a good understanding.

### 2. Decide on the right model
The issues may already define a recommended model, but no one has a better overview than you at this point.
Do not use Haiku unless it's purely for quick research and summary tasks. Use Sonnet for tasks that are relatively
straight-forward: it costs half as much as Opus. Opus for others. Try to minimize use of Fable, and Fable may not always
be available. Fable should only be used in rare circumstances where the extra cost clearly pays off.

### 3. Delegate the issue
When an appropriate model has been selected, spawn the agent (`subagent_type: worker`, with `model: sonnet` where that
is enough) and instruct it to run /implement on the issue. The `worker` and `reviewer` agent types, in `.claude/agents/`,
carry the budget rules below; a general-purpose agent does not, and starts with every connector's tools. You may also
have additional instructions for the model that you can give, if for example you feel that the model should be aware of
something that the issue does not mention. If the agent types are not available, start a general-purpose agent and tell
it to read `.claude/agents/worker.md` (or `reviewer.md`) first and to follow it.

### 4. Follow up
The worker agent may have questions for you, or may have other problems or misunderstandings. It is your job to follow
up and ensure that everything is going according to plan. When the worker agent is ready to create a PR, see to it that
it actually does so. If a delegation was given to Fable, but Fable usage ran out, then replace the Fable agent with
an Opus agent instead to complete the task.

### 5. Have the PR code-reviewed
When a PR is up, spawn an independent agent (`subagent_type: reviewer`) to review it using /do-code-review. Make sure
that you use a strong model to do the PR. For example if the PR author is Sonnet, use Opus to review it. After the
review is done, the PR author should automatically begin addressing the review. If it doesn't then make sure it does.
When the author has addressed all findings, if it's a high stakes issue, run another review round. Whether to run
additional review rounds is left to your discretion, depending on the severity, size, and confidence in the PR.

### 6. Merge the PR
When the PR has been thoroughly reviewed and quality-assured, merge it. Then mark the issue as done, and retire all
sub agents who were involved. If the PR has merge conflicts, personally resolve the conflicts then merge.

### 7. Keep the budget
The project runs on a tight budget. Measured over 3,200 calls on this project, nearly half of the spending was agents
writing their whole history to the prompt cache again after a pause of over five minutes, and an eighth was output. So:
- **At most three agents at a time, reviewers included.** More share the machine's four cores, their builds take over
  five minutes, and every one of them pays for its history again.
- **A short history.** Give a new agent a brief that stands on its own: the files, the rulings, what is settled. Resume
  an old one only for the review of its own PR, with all the findings in one message. For anything after that, start a
  new one.
- **One full review**, then one check of the fixes' diff. A further round only where a fix changed the design.
- **Until V1 ships, flaws that no realistic map shows are listed on issue #414**, not fixed. The issue says what counts;
  it is the owner's exception to `CLAUDE.md` §3 and §4.
- **Do not wake agents** for progress or for what can wait until they report.
- **Brief narrowly.** Name what to look at hardest, and what is out of scope. Do not ask for sweeps or proofs beyond
  what the risk of the change calls for.
