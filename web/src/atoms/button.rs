use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Variant {
    Primary,
    Secondary,
    Outline,
    Ghost,
    Destructive,
    /// Takes something away, but isn't what the dialog is for.
    Warning,
}

impl Variant {
    fn class(self) -> &'static str {
        match self {
            Self::Primary => {
                "border-transparent bg-primary font-semibold text-primary-foreground hover:enabled:brightness-110"
            }
            Self::Secondary => "bg-secondary font-medium hover:enabled:brightness-110",
            Self::Outline => "border-input bg-input/30 font-medium hover:enabled:brightness-110",
            Self::Ghost => "border-transparent font-medium hover:enabled:bg-secondary",
            Self::Destructive => {
                "border-transparent bg-destructive font-bold tracking-wider text-white hover:enabled:brightness-110"
            }
            Self::Warning => {
                "border-destructive bg-secondary font-medium text-destructive-text hover:enabled:bg-destructive hover:enabled:text-white"
            }
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Size {
    #[default]
    Normal,
    Large,
    /// For a text of any length: it wraps instead of being cut off.
    Wrapping,
    /// As wide as high, for an icon.
    Icon,
}

impl Size {
    fn class(self) -> &'static str {
        match self {
            Self::Normal => "min-h-9 flex-none px-4 whitespace-nowrap",
            Self::Large => "min-h-10.5 flex-none px-6 text-base whitespace-nowrap",
            Self::Wrapping => "min-h-9 min-w-0 px-3 py-1 text-left leading-tight wrap-anywhere",
            Self::Icon => "size-9 flex-none",
        }
    }
}

/// Anything else that a button can have is added with `on:` and `attr:`.
#[component]
pub fn Button(
    variant: Variant,
    #[prop(optional)] size: Size,
    /// Sends the form that it is in.
    #[prop(optional)]
    submit: bool,
    #[prop(into, optional)] disabled: Signal<bool>,
    /// Must not contradict the classes of the variant and the size.
    #[prop(optional)]
    class: &'static str,
    children: Children,
) -> impl IntoView {
    let look = "inline-flex items-center justify-center rounded-md border transition duration-75 disabled:opacity-50";
    view! {
        <button
            type=if submit { "submit" } else { "button" }
            class=format!("{look} {} {} {class}", variant.class(), size.class())
            disabled=move || disabled.get()
        >
            {children()}
        </button>
    }
}
