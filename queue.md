# WrOS Neon: how to take work from a queue

From now on a message may point you at a **queue** instead of one batch. A queue is a list of
batches for one area of the code. Other Neon sessions work other areas at the same time, so stay
inside your queue's files.

**You choose how much to take.** Work down the queue in order and fix as many findings as you can
in this run. When you are done, or when you are getting close to your turn or context limit,
stop at the end of a finding (never halfway through one) and package what you have. A partial run
is fine and expected: say in the report which findings you finished, which you checked and found
already fixed, and where you stopped. The next message picks up from there.

Package early rather than late: leave enough turns to run the checks and build the zip with
Python's `zipfile` (the `zip` tool may be missing). Everything else follows the round brief the
queue points to (branch, commit subjects, tests, help rule, building, report table, no credentials).
