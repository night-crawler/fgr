#[macro_export]
macro_rules! mk_filter_enum {
    (
        $name:ident,
        [
            $(
                $(#[cfg($cfg:meta)])?
                $opt_name:ident: $($alias:literal),+
            ),+
        ]
    ) => {

        #[derive(Debug, Eq, Clone, PartialEq)]
        pub enum $name {
            $(
                $(#[cfg($cfg)])?
                $opt_name,
            )+
        }

        impl $crate::parse::traits::AliasExt for $name {
            #[deny(unreachable_patterns)]
            fn from_alias(alias: &str) -> Option<Self> {
                match alias {
                    $(
                        $(#[cfg($cfg)])?
                        stringify!($opt_name) $(| $alias)+ => Some(Self::$opt_name),
                    )+
                    _ => None,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Debug::fmt(self, f)
            }
        }

    }
}
