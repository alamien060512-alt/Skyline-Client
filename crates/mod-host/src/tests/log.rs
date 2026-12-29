use super::*;

/// A guest importing `log` links, and calls past the line allowance neither trap nor fail.
#[test]
fn a_guest_logs_across_the_component_boundary() {
    let source = r#"(component
      (type $log-type (instance
        (type $level (enum "info" "warning" "error"))
        (export "level" (type $exported (eq $level)))
        (export "write" (func (param "level" $exported) (param "message" string)))))
      (import "$LOG" (instance $log (type $log-type)))
      (core module $memory (memory (export "memory") 1) (data (i32.const 0) "hello"))
      (core instance $memory (instantiate $memory))
      (core func $write (canon lower (func $log "write") (memory (core memory $memory "memory"))))
      (core module $m
        (import "host" "write" (func $write (param i32 i32 i32)))
        (func (export "init"))
        (func (export "frame") (local $n i32)
          (loop $next
            (call $write (i32.const 1) (i32.const 0) (i32.const 5))
            (local.set $n (i32.add (local.get $n) (i32.const 1)))
            (br_if $next (i32.lt_u (local.get $n) (i32.const 100))))))
      (core instance $i (instantiate $m
        (with "host" (instance (export "write" (func $write))))))
      (func (export "init") (canon lift (core func $i "init")))
      (func (export "frame") (canon lift (core func $i "frame"))))"#
        .replace("$LOG", &interface("log"));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mod.wat");
    std::fs::write(&path, source).unwrap();
    let mut host = ModHost::load(&path).unwrap();
    host.frame(false).unwrap();
    host.frame(false).unwrap();
}
