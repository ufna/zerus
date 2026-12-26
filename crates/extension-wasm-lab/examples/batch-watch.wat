;; kiln.batch-watch. Return the share of failed tool outcomes in basis
;; points, rounded to the nearest integer. With no outcomes return -1.
(module
  (func (export "summarize_v1") (param $finished i32) (param $failed i32)
    (result i32) (local $total i32)
    (local.set $total (i32.add (local.get $finished) (local.get $failed)))
    (if (result i32) (i32.eqz (local.get $total))
      (then (i32.const -1))
      (else
        (i32.div_u
          (i32.add
            (i32.mul (local.get $failed) (i32.const 10000))
            (i32.shr_u (local.get $total) (i32.const 1)))
          (local.get $total))))))
