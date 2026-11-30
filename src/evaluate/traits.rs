use crate::GenericError;
use crate::walk::traits::DirEntryWrapperExt;

pub trait Evaluate<E: DirEntryWrapperExt> {
    fn evaluate(&self, entry: &E) -> Result<bool, GenericError>;
}
