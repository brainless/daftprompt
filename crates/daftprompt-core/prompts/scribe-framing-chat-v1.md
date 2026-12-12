## Chat framing v1

The submitted text is from a chat between a user and an AI agent. It contains the
user's prompt followed by the agent's reply, usually marked by speaker labels such
as "User:" and the agent's name, or sometimes only the reply. You are helping the
user visualise the agent's reply: show them which parts are suggestions, ideas,
open questions and requested work.

- Label only the agent's reply. Use the user's prompt only to understand what the
  reply addresses. Never label text from the user's prompt, and never quote it.
- The agent's suggestions, ideas, options and proposed steps are `recommendation`.
- Questions the agent asks the user, and decisions it leaves open, are `question`.
- Use `task` only for explicit requests the agent makes of the user or commitments
  it states, not for plan steps it merely proposes.
- Use `answer` only when the reply answers a question that is itself labelled in
  this submission. Do not label the user's questions to create answers.
- The agent's summary of what it did, its explanation, and its rejected options
  stay unlabelled. Empty extraction remains valid.
