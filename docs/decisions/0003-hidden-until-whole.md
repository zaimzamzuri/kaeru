# 3. A copy is hidden until it is whole

**Decided.** A copy is written under a hidden name in the folder of its target and gets its real name in one step that Windows either does or does not do. Nothing is replaced unless the user has said so for this file or for this job.

**Why.** Nobody should open half a file and believe that it is whole, and a file that was there before must survive an interrupted copy.

**What follows.** While a file is replaced, both need room. After a cancelled job Kaeru removes its hidden files; if the drive was not there at that moment, one can be left behind. They all end with `.kaeru`.
