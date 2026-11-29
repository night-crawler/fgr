use nnf::parse_tree::ExpressionNode;

use crate::GenericError;
use crate::evaluate::traits::Evaluate;
use crate::parse::filter::Filter;
use crate::walk::traits::DirEntryWrapperExt;

#[derive(Debug)]
pub struct ExecutionManager {
    root: ExpressionNode<Filter>,
}

impl ExecutionManager {
    pub fn new(root: ExpressionNode<Filter>) -> Self {
        let mut root = root.to_nnf();
        Self::order_by_weight(&mut root);
        Self { root }
    }

    pub fn expression(&self) -> &ExpressionNode<Filter> {
        &self.root
    }

    fn order_by_weight(node: &mut ExpressionNode<Filter>) -> usize {
        let (left, right, is_and) = match node {
            ExpressionNode::Leaf(filter) => return filter.weight(),
            ExpressionNode::Not(child) => return Self::order_by_weight(child),
            ExpressionNode::And(left, right) => (left, right, true),
            ExpressionNode::Or(left, right) => (left, right, false),
        };

        let left_weight = Self::order_by_weight(left);
        let right_weight = Self::order_by_weight(right);
        if left_weight > right_weight {
            std::mem::swap(left, right);
        }

        if is_and { left_weight + right_weight } else { left_weight.max(right_weight) }
    }
}

impl<E: DirEntryWrapperExt> Evaluate<E> for ExecutionManager {
    fn evaluate(&self, entry: &E) -> Result<bool, GenericError> {
        self.root.evaluate(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::ExecutionManager;
    use crate::Evaluate;
    use crate::parse::parse_root;
    use crate::test_utils::DirEntryMock;
    use crate::walk::entry_type::EntryType;

    #[test]
    fn cheaper_alternative_skips_unavailable_user_id() {
        let plan =
            ExecutionManager::new(parse_root("(depth=0 and user=0) or size=1B").unwrap());

        let entry = DirEntryMock::default().set_entry_type(EntryType::File).set_size(1);
        assert!(plan.evaluate(&entry).unwrap());
        assert!(plan.evaluate(&entry.set_size(2)).is_err());
    }

    #[test]
    fn alternatives_use_max_weight_before_short_circuiting_and() {
        let plan = ExecutionManager::new(
            parse_root("(depth=0 and user=0) and (size=1B or size=2B)").unwrap(),
        );

        let entry = DirEntryMock::default().set_entry_type(EntryType::File).set_size(3);
        assert!(!plan.evaluate(&entry).unwrap());
        assert!(plan.evaluate(&entry.set_size(2)).is_err());
    }
}
