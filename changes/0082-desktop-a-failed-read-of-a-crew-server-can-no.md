---
section: Fixed
areas: desktop
---
**Desktop: a failed read of a crew server can no longer schedule a retry after the store was disposed, and every desktop test file now has to clean up after itself.** `crew.dispose()` also drops the reads still in flight (one that failed later scheduled a retry nobody owned), and the 22 test files that left a crew store retry timer pending clean it up; the strict check of test/setup.ts, which only three files opted into, now applies to every file.
