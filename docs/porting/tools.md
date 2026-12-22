# Port notes: developer tools (build, run, test)

Java files: build.sh, run.sh, test.sh.

## Scripts at the repository root

All are bash and call no java, javac, jar, jlink, jpackage or keytool.

- build.sh: `cargo build --release -p rustsuite`, then "Built target/release/rustsuite (<size>)".
- run.sh: the scale argument (`./run.sh 2`), RUSTSUITE_SCALE (which wins over the argument, as
  before) and the fixed SCALE default, exported as RUSTSUITE_SCALE for the app; MALLOC_ARENA_MAX
  defaults to 2; "target/release/rustsuite not found. Build it first:  ./build.sh" when there is no
  build; the remaining arguments go to the app.
- test.sh: `cargo test --workspace "$@"` with what the Java test.sh set up: a scratch folder
  removed afterwards holding the settings file (RUSTSUITE_SETTINGS) and the temporary files
  (TMPDIR, TMP, TEMP), settings held in memory (RUSTSUITE_TEST_IN_MEMORY_SETTINGS=true, Java's
  `-Drustsuite.test.inMemorySettings`), and the smallest font size (RUSTSUITE_FONT_SIZE=11, Java's
  `-Drustsuite.fontSize=11`).
