---
section: Fixed
areas: cli
---
**Contributing: the linear-versus-quadratic tests read the work, not the machine.** Four CI runs failed a linear pass on four tests (`session`, `bracketColors`, `scaling`, #1293) with ratios of 25.8 to 31.6 against a bound of 24, because `process.cpuUsage` counts the CPU of every thread of the process (JIT, GC, workers). `apps/desktop/test/scaling.ts` now times the calling thread only (`process.threadCpuUsage`), samples the two sizes alternately, passes on the best of three rounds (a quadratic pass reads 40 or more in every round and still fails, proven once per test), and prints every round's ratio in the failure message (`expectLinear`, `expectQuadratic`).
