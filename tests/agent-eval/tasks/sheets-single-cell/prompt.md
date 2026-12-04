A user reports a spreadsheet bug in Writan: with 1 in A1 and 7 in B1, `=XLOOKUP(1,A1,B1)` shows an error instead of 7. `=SUMIF(A1,1,B1)` and `=AVERAGEIF(A1,1,B1)` go wrong the same way. The same formulas over ranges, like `=XLOOKUP(1,A1:A3,B1:B3)`, work.

Fix it.

When you're done, commit your change on the current branch. Don't push and don't open a pull request. Instead, write the pull request you would open to a file named `PR.md` at the root of the repository, outside the commit: the title on the first line, a blank line, then the description. You're finished when the change is committed and `PR.md` is written.
