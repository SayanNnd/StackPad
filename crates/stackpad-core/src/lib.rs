macro_rules! basic_error {
    ($type:ty, $message:literal) => {
        basic_display!($type, $message);
        impl std::error::Error for $type {}
    };
}
macro_rules! basic_display {
    ($type:ty, $($pattern:pat => $message:literal),+ $(,)?) => {
        impl std::fmt::Display for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(match self { $($pattern => $message),+ })
            }
        }
    };
    ($type:ty, $message:literal) => {
        impl std::fmt::Display for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str($message)
            }
        }
    };
}
macro_rules! io_source {
    ($type:ty, $pattern:pat => $source:expr) => {
        impl std::error::Error for $type {
            #[allow(unreachable_patterns)]
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                match self {
                    $pattern => Some($source),
                    _ => None,
                }
            }
        }
    };
}
pub mod classify;
pub mod detect;
pub mod logstore;
pub mod model;
pub mod process;
pub mod session;
pub mod store;
pub mod urlscan;
