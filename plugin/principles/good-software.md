# Good software

## 1. Keep it simple

- **Question the problem.** A wrong problem definition introduces accidental complexity. Every requirement must justify the complexity it adds.
- **Find the underlying structure.** Good design leads to general rules; poor design leads to a complex implementation. Special cases signal a missing or wrong concept.

## 2. Make the structure declarative

- **Keep a single source of truth.** Declare every rule once and derive the rest. Code is the source, not comments.
- **Separate concerns.** Each part knows only its own responsibility, not the details of the others.
- **Parts compose without extra rules.** If combining two parts needs a special condition, the boundary is wrong.
- **Make illegal states unrepresentable.** Parse, don't validate; structure guarantees invariants, tests verify behavior.

## 3. Strategic over tactical programming

- **Expose problems rather than hide them.** Fail fast; a silent fallback keeps the code running but hides the cause.
- **Fix the cause, not the symptom.** Working code is not enough; understand why the problem happens, then repair the design that allowed it.
- **Keep it clean.** Existing code sets the pattern for the next change, so leave no dead code, duplicate paths, or workarounds behind.
