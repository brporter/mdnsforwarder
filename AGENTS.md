# Repository guidelines

## Summary

Keep changes focused, document current behavior and verify each pull
request before merging.

## SOLID principles

Strictly follow all five SOLID principles when designing, writing and
reviewing code.

1. **Single responsibility**. Give each module one reason to change.
2. **Open/closed**. Design modules so new behavior can extend them
   without changing existing code.
3. **Liskov substitution**. Ensure any subtype can replace its base type
   while preserving the behavior callers rely on.
4. **Interface segregation**. Keep interfaces focused so callers depend
   only on the operations they use.
5. **Dependency inversion**. Make high-level policy and low-level details
   depend on abstractions. Keep those abstractions independent of the
   implementation details.

## Coding, Comment, and Commit Style
- When writing something intended for human consumption, (comment, commit message, reply to prompt) use as few words as possible. Pick every word meticulously to reduce the volume to a strict minimum. Be down to the point. Less is more.

- Avoid superlatives and praise. Stop telling me I am absolutely right. Give me the cold hard truth.

- Avoid magic numbers and strings by extracting recurring or meaningful values into descriptive constants (const) or enums. Keep self-explanatory, one-off values inline to avoid clutter. If a value comes from a spec (e.g. HTTP 200 OK), use a constant regardless.

- Reduce code indentation. Avoid Arrow Anti-Pattern. Leverage early return and continue.

- Keep function names short. Less than 30 characters.

- Use enums instead of booleans for function parameters.

- Let the reader of the code breathe. Add empty lines between logical blocks of code.

- Add a small, to the point, comment to explain *what* the block does and *why*. Use examples when possible. Propose ASCII drawings to explain complete systems.

- Treat member visibility changes as a breaking design shift. Keep all fields and functions private unless external access is strictly required by the design. Prompt the user for explicit approval before changing any access modifier from private to internal or public.

- Program to levels of abstraction. Lower-level mechanics (e.g., raw hardware I/O, sector parsing, direct socket streams) must be encapsulated in a dedicated driver/abstraction layer. Expose clean, high-level APIs to the rest of the application so calling code works with domain concepts, not raw implementation details.

- Don't touch blocks of code unrelated to the feature you implement. e.g. Don't add comments to a block of code if you did not create it or modify it. As much as possible try to minimize the number of changed lines when implementing a feature.

- Strictly adhere to the layered boundary hierarchy: each layer may only communicate with its immediate neighbor directly below it. Never "punch holes" through layers (e.g., controllers or UI components must never directly call database queries, raw hardware drivers, or low-level network clients; always route through the intermediate service/abstraction layer).

- Always use {}, even on a one-line "if" statement.

Sign every commit, including merge commits. Use a signing key that GitHub
verifies for your account. Never bypass signing. A sign-off line alone
does not sign a commit.

When you write a commit message, follow these 7 rules:
Rule 1: Separate the subject line from the body with a single blank line.
Rule 2: Limit the subject line to 50 characters (72 is the absolute hard limit).
Rule 3: Capitalize the first letter of the subject line.
Rule 4: Do not end the subject line with a period.
Rule 5: Use the imperative mood in the subject line (e.g., "Fix bug," "Add feature,"
        not "Fixed" or "Adds"). Test formula: It must complete the sentence: "If applied,
        this commit will [your subject line here]".
Rule 6: Wrap the body text manually at 72 characters to prevent Git formatting issues.
Rule 7: Use the body to explain what and why vs. how. Assume the code explains the how;
        the message must explain the context and reasoning.

- If the prompt indicates that a bug is being fixed, don't write the fix right away. First write the test. Observe it failing. Then write the fix. And observe the test passing.

## Documentation Style

- Include a “Summary” section only in document artifacts, including
  written plans. State the intended outcome.
- Omit “Summary” sections from pull requests, wikis, code comments and
  all other non-document artifacts.
- Always write in active voice and plain English. Avoid jargon.
- Keep section titles and subtitles short. Name the topic directly.
- Refer to other sections by title or describe their topic. Never use
  section identifiers such as `D1` in cross-references.
- Place code references beside the explanation they support. Include the
  file path and line numbers. Never collect code references at the end
  of the document.
- Never use an em-dash

### Temporary documentation

Store temporary documentation and design explanations in `.tmp/` at the
project root.

### Project plans

Store plans and ideas intended for implementation as Markdown files in
`docs/todo/`. Treat everything in that folder as unimplemented. When you
implement a plan, delete its file in the same PR. Move any lasting setup
or operating instructions into the relevant project documentation.

## Testing

Classify tests by the setup they require.

- Unit tests run without special infrastructure. They may use real UDP
  sockets, loopback addresses, multicast, and operating system calls.
  Running the test binary in a Linux container does not change that.
- Integration tests require explicit infrastructure, such as an Avahi
  daemon or hosts connected through separately configured networks.

All tests must run on GitHub-hosted Actions runners. Automate setup and
cleanup for integration tests. Use isolated container networks for tests
that need separate LANs. Keep tests independent of physical devices,
production networks, and self-hosted runners.

## Pull requests

Create each feature branch from the latest `main` in its own Git worktree.
Place each worktree alongside the project folder under the same parent
directory.

Every change requires a PR.
Use the requesting human’s name and GitHub account in the body, for example
`Responsible: Bryan Porter (@brporter)`. The named person owns the decisions,
review and impact of the change. The PR description may explain how you used AI
tools. Reserve authorship, signatures and sign-off for
people. Keep tool names out of the title and commit attribution.

PRs must build the project, pass all unit tests and cover 100% of
executable production lines. Add tests for missed paths. Never lower a
threshold or exclude handwritten code to make CI pass.
Closing an unmerged PR does not publish anything.
