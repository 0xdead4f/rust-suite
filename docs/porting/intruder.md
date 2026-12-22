# Port notes: intruder

Java files: AttackType.java, PayloadGenerator.java (trait), AbstractGenerator.java (its base list folded into the transforming generators), SimpleListGenerator.java, RuntimeFileGenerator.java, NumbersGenerator.java, DatesGenerator.java, BruteForcerGenerator.java, NullPayloadsGenerator.java, CharacterSubstitutionGenerator.java, CaseSubstitutionGenerator.java, CustomIteratorGenerator.java, CharacterBlocksGenerator.java, CharacterFrobberGenerator.java, BitFlipperGenerator.java, PayloadRules.java, PayloadProcessor.java (processor logic; RuleDialog ported as a field/accept model only, no Swing), PayloadSet.java (model logic; panel is UI), ResponseGrep.java, AttackFilter.java, AttackFile.java, AttackEngine.java, ResultsWindow.java (only the Result record + CellValue/ColumnClass; window/table/CSV are UI), IntruderTool.java (only configText/configFrom/withHost/originalValues round-trip + MARK; start-attack wiring and menus are UI), OptionsPanel.java (options state + accessors: engineOptions/responseGrep/grepExpressions/followRedirects/prefersHttp2; Swing layout is UI), IntruderSettingsPanel.java (settings keys only), PositionsPanel.java (MARK constant only)

## API

Module `rustsuite_core::intruder` (re-exports everything):

AttackType enum {Sniper(default),BatteringRam,Pitchfork,ClusterBomb}: label(), name(), value_of(&str)->Option, set_count(i32)->i32, request_count(i32,&[i32])->i64 (saturating), ordered()->[;4], Display.

trait PayloadGenerator: Send+Sync { label()->&'static str; generate()->Vec<String>; count()->i32; as_any_mut()->&mut dyn Any; set_base(Vec<String>){} }. CAP=100_000. 12 generator structs (SimpleList, RuntimeFile, Numbers, Dates, BruteForcer, NullPayloads, CharacterSubstitution, CaseSubstitution, CustomIterator, CharacterBlocks, CharacterFrobber, BitFlipper), each pub-field config + Default = Java defaults.

PayloadRules: consts CASES/ENCODINGS/DECODINGS/RAW + assoc fns hashes(), substring, reverse_substring, modify_case, match_replace, encode, decode, hash, replace_each; pub(crate) url_decode/hex_decode/html_decode/digest.

RuleKind enum (12 kinds; VALUES; label(); Display). Rule{enabled,kind,a,b,from,length,location}: new/describe. PayloadProcessor{rules:Vec<Rule>,encode_on:bool,url_chars:String}: new, all_enabled, toggle_all, remove(Option<usize>), move_rule, row, process_plain, uses_base, apply, url_encode, skips, apply_case; consts COLUMNS/ENCODE_LABEL/DEFAULT_URL_CHARS. RuleDialog field model: consts PICK/GUIDANCE/PROCESSORS; title(existing), new(existing), accept()->Option<Rule>, number().

PayloadSet{selected:usize,processor:PayloadProcessor} (+ private Vec of the 12 generators in Java order): new, labels(), generator_mut(i)->&mut dyn PayloadGenerator, set_base, count()->i32, uses_base, payloads(base)->Vec<String>, materialise(base)->(Vec<String>,HashMap<String,String>) (the payloads and Java's originals(base) from one generation).

ResponseGrep: Match{simple()}, Extract{new(..),caption()}, Payloads{OFF,new()}, PAYLOAD_COLUMN. new(Option<Match>,Option<Vec<Extract>>,Option<Payloads>), column_count/column_names/column_classes, set_originals(HashMap), evaluate(Option<&HttpMessage>,Option<&[Option<String>]>)->Vec<CellValue>.

CellValue{Null,Int,Long,Bool,Str} + tag(). ColumnClass{Integer,Long,Boolean,String} + tag()/from_tag(). Result{number:i32,payload:Option<String>,svc,request,response:Option<HttpMessage>,status:i32,length:i64,millis:i64,error:Option<String>,extra:Vec<CellValue>,sent_at,first_byte}: new(10 args), with_timing(12 args).

AttackFilter(Clone,Default): new, all, accepts(&Result,Option<&str>,bool), found, summary().

AttackFile: EXTENSION, caps consts; Saved{title,extra_columns,extra_classes,results}; write(&mut impl Write,Option<&str>,&[String],&[ColumnClass],&[Result])->io::Result<()>; read(&mut impl Read)->io::Result<Saved>.

config_text: MARK:char='\u{00A7}'; config_text(&BTreeMap)->String; config_from(Option<&str>)->BTreeMap; with_host(marked,&HttpService)->String; original_values(marked).

trait AttackWindow: Send+Sync { set_total(usize); add_result(Result); finished(); auto_paused(i32) }. AttackEngine::new(Arc<SuiteContext>, HttpService, marked_text:String, AttackType, positions:i32, payloads_per_set:Vec<Vec<String>>, ResponseGrep, threads:i32, follow_redirects:bool, throttle_ms:i64, HttpMode, Arc<dyn AttackWindow>, Options). Methods: start(), stop(), set_paused(bool). Options struct (pub fields, Default = Java). consts MAX_REQUESTS=50_000, PAYLOAD_KEPT=100; stored_payload(Option<&str>,bool). Workers are named threads "intruder-attack".

IntruderSettings: assoc consts for all settings keys (followRedirects/side.*/autoPlace/newTab/close.*/lists/lists.dir).

OptionsPanel (pub fields, Java defaults): apply_defaults(&Settings), follow_redirects()->bool, prefers_http2(Option<&Settings>)->bool, engine_options()->Options, response_grep()->ResponseGrep, grep_expressions()->Vec<String>. const DEFAULT_GREP[15].

Threading: worker pool drains Arc<Mutex<VecDeque<Combo>>>; AtomicI32 request/done counters; Signal(AtomicBool+Condvar) for interruptible pause/throttle sleeps; Debug::catch wraps each request.

## What the UI layer must do

The GPUI/Swing layer still has to build these (none of it belongs in core):

Views/panels: PayloadsPanel (MAX_SETS=8 payload-set tabs, generator picker, per-set config sub-panels for each of the 12 generators), PositionsPanel (marker insert/clear logic, auto-place, the default request editor; core only exposes MARK), TargetPanel (host/port/TLS), ResultsWindow (the results table with FIXED=11 base columns + grep columns, CSV export, time formatting, and the close policy), OptionsPanel/IntruderSettingsPanel Swing layouts (core exposes the state + accessors and the setting keys), AttackConfigDialog and AttackFilterDialog, RuleDialog (core gives the field/accept model + PICK/GUIDANCE/PROCESSORS consts), ExpressionList editor (core uses Vec<String>).

AttackWindow trait is implemented by ResultsWindow: set_total/add_result/finished/auto_paused drive the table and the pause UI; add_result and finished arrive on worker threads, so the UI must marshal to the main thread.

Start-attack wiring the UI owns: compute per-position base via original_values(marked); PayloadSet::set_base(base) then materialise(base) for the payloads and originals; pass the per-set payload vectors and the merged ResponseGrep (set_originals from the combined originals maps, with_host applied to the marked request) into AttackEngine::new; choose HttpMode by calling NetworkConfig::speaks_http2 on a background probe thread named "intruder-http2-default".

FormState save/restore keys the UI must serialize: "attackType", "payloads/", "pool/", "settings/". Custom payload-lists directory (IntruderSettings::LISTS / LISTS_DIR) and SimpleListGenerator's customLists supplier + the list chooser/load/paste actions. Menus and their strings, and the running/finished close policy (IntruderSettings::CLOSE_RUNNING / CLOSE_FINISHED).

## Deviations from the Java

- Cluster-bomb request_count: the product of per-position counts saturates to i64::MAX instead of overflowing, unlike Java long multiplication wrap.
- DatesGenerator: java_date_pattern implements a subset of SimpleDateFormat (y/M/d/E/D letters + quoted literals); any unsupported pattern falls back to ISO 'yyyy-MM-dd'. chrono's own year range applies, so extreme Java dates may differ.
- NumbersGenerator: parse_double/double_to_string are approximations of Java Double parsing/formatting (accept Infinity/NaN, append '.0'); non-canonical float text may format slightly differently.
- User regexes use fancy_regex with Unicode `(?i)`; Java's Pattern.CASE_INSENSITIVE is ASCII-only unless UNICODE_CASE is set, so some non-ASCII case folding differs.
- PayloadRules hash list is a fixed 13 names (MD2..SHA3-512) with the common aliases; Java's full JCA/OID alias table is not reproduced.
- Attack history is recorded on the worker threads, not the Swing EDT.
- request/response are cloned into Result and into the LogEntry rather than shared by reference.
- Properties/config_text port: keys are emitted sorted (BTreeMap), the date comment uses a numeric zone offset, and line ends are '\n'; Java uses insertion order, a named zone, and the platform line separator.
- AttackFile::read loads the whole stream into memory before parsing; null column names read back as ""; I/O failures use Rust io::Error texts.
- AttackEngine worker pool is a VecDeque+Condvar queue with a Signal (AtomicBool+Condvar) for interruptible sleeps, instead of Java ExecutorService.shutdownNow() thread interrupts.
- toLowerCase/isLetter in proper_case/apply_case are BMP-only approximations of Java's Character methods.
- Added `as_any_mut` to the PayloadGenerator trait (for UI downcasting) and omitted Java's `config()` reflection accessor.
- Name changes: Java inner enum `Kind` -> `RuleKind`; the results record -> `Result` (imported in tests as `AttackResult`); `IntruderSettingsPanel` keys -> `IntruderSettings`; Java `ExpressionList` -> `Vec<String>`.
- stored_payload and the grep extract truncation count chars (one per Latin-1 byte) rather than Java UTF-16 units.

## Open issues

- No functional gaps in the ported logic: no todo!/unimplemented!/placeholders; all 7 Java test classes + the Rust-only engine test are green in main.
- DatesGenerator formatter is a subset of SimpleDateFormat (unsupported patterns fall back to ISO) — see deviations; a fuller pattern engine is only needed if the UI exposes arbitrary patterns.
- NumbersGenerator double parse/format are approximations of java.lang.Double — see deviations.
- Intentionally left to the UI layer (not core), so not ported: PayloadsPanel (MAX_SETS=8), PositionsPanel marker logic + default request, TargetPanel, ResultsWindow (columns/FIXED=11/CSV/time format/close policy), AttackFilterDialog, AttackConfigDialog, ExpressionList editor, OptionsPanel.describe(Extract) + extract-table editing + restore sections, SimpleListGenerator customLists supplier + list chooser/load/paste, the IntruderTool start-attack orchestration + menus + save/restore state.
- Repo is modified concurrently by other workflow agents; the full-suite total will keep drifting as they land tests, but the intruder subset (35 ported/engine + 19 unit) and clippy are self-contained and green.

## Tests

- attack_config_text_test.rs (AttackConfigTextTest): a_configuration_comes_back_as_it_went_awkward_characters_included <- round-trips a marked config through configText/configFrom
- attack_config_text_test.rs: text_that_is_not_a_configuration_gives_nothing_to_apply <- non-config text yields empty map
- attack_file_test.rs (AttackFileTest): an_attack_reads_back_as_it_was_saved <- write then read preserves title/columns/classes/results
- attack_file_test.rs: a_file_that_is_not_a_saved_attack_is_refused <- bad magic -> 'not a saved attack file'
- attack_file_test.rs: a_truncated_file_is_refused_not_half_read <- truncated stream -> error, nothing half-applied
- attack_filter_test.rs (AttackFilterTest): a_new_filter_wants_everything_and_says_so <- default filter accepts all; summary text
- attack_filter_test.rs: status_classes_are_hidden_one_by_one <- toggling show2xx..5xx
- attack_filter_test.rs: the_search_term_looks_in_the_payload_the_request_and_the_response
- attack_filter_test.rs: notes_highlights_and_unanswered_requests
- intruder_options_test.rs (IntruderOptionsTest): engine_options_carry_the_reference_defaults
- intruder_options_test.rs: long_payloads_are_shortened_and_the_attack_is_not_saved_unless_asked
- intruder_options_test.rs: a_payload_is_cut_to_its_start_only_when_full_payloads_are_off_and_it_is_long
- intruder_options_test.rs: the_default_grep_match_list_matches_the_reference_markers
- intruder_options_test.rs: redirections_connection_reuse_and_auto_pause_start_as_the_reference_has_them
- intruder_options_test.rs: the_http2_preference_is_the_projects_unless_the_attack_overrides_it
- intruder_options_test.rs: the_grep_match_list_flags_nothing_until_it_is_switched_on
- intruder_options_test.rs: a_fresh_engine_options_has_safe_defaults
- payload_generators_test.rs (PayloadGeneratorsTest): custom_iterator_pairs_every_item_with_its_separators_fastest_on_the_right
- payload_generators_test.rs: character_blocks_repeat_the_base_string_across_a_length_range
- payload_generators_test.rs: character_frobber_raises_one_characters_code_per_variant
- payload_generators_test.rs: bit_flipper_flips_each_selected_bit_of_every_byte
- payload_processor_test.rs (PayloadProcessorTest): skip_if_matches_flags_only_payloads_that_match_the_regex
- payload_processor_test.rs: every_rule_type_does_what_it_is_named_for
- payload_processor_test.rs: each_encoding_and_each_decoding_back
- payload_processor_test.rs: the_raw_payload_and_the_base_value_are_put_in
- payload_processor_test.rs: the_rule_window_has_a_box_for_every_type_that_needs_one
- payload_processor_test.rs: case_transforms_behave_as_named
- response_grep_test.rs (ResponseGrepTest): simple_grep_match_is_case_insensitive_by_default_and_literal
- response_grep_test.rs: grep_match_honours_case_regex_and_header_exclusion
- response_grep_test.rs: grep_extract_takes_the_text_between_two_delimiters
- response_grep_test.rs: grep_extract_by_regex_takes_the_first_group
- response_grep_test.rs: grep_payloads_counts_reflections_of_the_submitted_payloads
- response_grep_test.rs: columns_line_up_with_the_values_and_survive_a_missing_response
- attack_engine_test.rs (Rust-only, no Java original): a_sniper_attack_runs_a_baseline_then_every_payload <- worker pool, substitution, history, baseline-first over a local TcpListener
- Plus 19 intruder lib unit tests (#[cfg(test)] modules): attack_type (1), payload_generator (1), payload_rules (2), payload_processor (2), generators/dates (1), generators/bit_flipper (1), generators/custom_iterator (1), config_text (1), payload_set (1), attack_engine (2), response_grep + others covering the remaining 6

## Shared changes

- crates/rustsuite-core/Cargo.toml: added deps `md2 = "0.10"` and `sha3 = "0.10"`
- crates/rustsuite-core/src/lib.rs: added `pub mod intruder;`
- Cargo.lock: gained keccak 0.1.6, md2 0.10.2, sha3 0.10.9 (transitively)
- No core-group files were modified.
