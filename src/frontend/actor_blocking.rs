//! Standard-library intrinsics for the typed blocking-worker adapter.
use super::*;
use crate::threading::ThreadOp;

impl Lower<'_> {
    fn blocking_witness(
        &mut self,
        hint: &Expr,
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<crate::nominal::Nominal<crate::sum::EnumType>> {
        let Ty::Enum(option) = self.value(hint, ops)? else {
            return Err(at.error("expected an Option[E] error type witness"));
        };
        if !option.is_option() {
            return Err(at.error("expected an Option[E] error type witness"));
        }
        let error = crate::threading::blocking_error(&option.get().variants[1].fields[0])
            .map_err(|why| at.error(why))?
            .clone();
        ops.push(Op::Drop);
        Ok(error)
    }

    pub(super) fn actor_blocking_value(
        &mut self,
        intrinsic: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        match (intrinsic, args) {
            ("__actor_blocking_pack", [error]) => {
                let ty = self.value(error, ops)?;
                let error = crate::threading::blocking_error(&ty).map_err(|why| at.error(why))?;
                ops.push(Op::Enum(crate::sum::EnumOp::Tag(error.clone())));
                ops.push(Op::Cast(Ty::U64));
                Ok(Some(Ty::U64))
            }
            ("__actor_blocking_format", [hint]) => {
                let e = self.blocking_witness(hint, at, ops)?;
                ops.push(Op::Thread(ThreadOp::BlockingFormat(Ty::Enum(e))));
                Ok(Some(Ty::U64))
            }
            ("__actor_blocking_unpack", [word, hint]) => {
                if self.value(word, ops)? != Ty::U64 {
                    return Err(at.error("expected a blocking error tag of type u64"));
                }
                let e = self.blocking_witness(hint, at, ops)?;
                ops.push(Op::Thread(ThreadOp::BlockingDecode(e.clone())));
                Ok(Some(Ty::Enum(e)))
            }
            ("__actor_blocking_token", [frame]) => {
                if self.value(frame, ops)? != Ty::U64 {
                    return Err(at.error("expected an opaque blocking job frame"));
                }
                ops.push(Op::Thread(ThreadOp::BlockingToken));
                Ok(Some(Ty::CancellationToken))
            }
            _ => Err(at.error("invalid blocking worker adapter arguments")),
        }
    }

    pub(super) fn actor_blocking_function(
        &mut self,
        intrinsic: &str,
        args: &[Expr],
        at: &Token,
        ops: &mut Vec<Op>,
    ) -> Result<Type> {
        let [function] = args else {
            return Err(at.error("expected a blocking worker function"));
        };
        let mut selected = Vec::new();
        let Ty::Callable(sig) = self.value(function, &mut selected)? else {
            return Err(at.error("a blocking worker requires a capture-free function"));
        };
        let worker = if intrinsic == "__actor_blocking_entry" {
            let [Ty::U64, Ty::Callable(worker)] = &sig.inputs[..] else {
                return Err(
                    at.error("blocking entry must accept the job frame and worker function")
                );
            };
            let [Op::FunctionAddress(name, _)] = selected.as_slice() else {
                return Err(at.error("blocking entry requires a named adapter"));
            };
            if sig.output.is_some() {
                return Err(at.error("blocking entry must return ()"));
            }
            ops.push(Op::Thread(ThreadOp::BlockingEntry(
                name.clone(),
                native_worker(worker),
            )));
            worker
        } else {
            ops.extend(selected);
            ops.push(Op::Thread(ThreadOp::BlockingCode(
                sig.clone(),
                native_worker(&sig),
            )));
            &sig
        };
        let matches_arguments = matches!(&worker.inputs[..],
            [Ty::Class(bytes), Ty::Ref(deadline,false), Ty::Ref(token,false)]
                if bytes.name.as_ref() == BYTES_CLASS &&
                matches!(deadline.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.time.Deadline") &&
                **token == Ty::CancellationToken)
            || native_worker(worker);
        let error = worker.output.as_ref().and_then(crate::exports::result_payloads)
            .and_then(|(ok, error)| matches!(ok, Ty::Class(bytes) if bytes.name.as_ref()==BYTES_CLASS).then_some(error))
            .filter(|_| matches_arguments)
            .ok_or_else(|| at.error("expected a blocking worker taking Bytes and either &Deadline and &CancellationToken or &NativeContext, and returning Result[Bytes, E]"))?;
        crate::threading::blocking_error(error).map_err(|why| at.error(why))?;
        Ok(Some(Ty::U64))
    }
}

// The separate signature keeps callable target checking precise when the
// same program submits to both kinds of pool with the same error enum.
fn native_worker(sig: &crate::op::CallableSig) -> bool {
    matches!(&sig.inputs[..], [Ty::Class(bytes), Ty::Ref(context, false)]
        if bytes.name.as_ref() == BYTES_CLASS &&
        matches!(context.as_ref(), Ty::Class(c) if c.name.as_ref() == "std.actor.blocking.NativeContext"))
}
