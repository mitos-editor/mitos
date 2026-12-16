example (xs : List Nat) : List.any xs (fun x => x == 0) = true := by sorry
--            ^ @type
--                 ^ @type
--                        ^ @function
example : Fin (Nat.succ 0) := by sorry
--        ^ @type
--             ^ @function
example : Lean.Expr := by sorry
--        ^ @type
example : Fin («value.Index» 0) := by sorry
--             ^ @function
