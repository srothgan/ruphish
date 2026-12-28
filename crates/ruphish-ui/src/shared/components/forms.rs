use super::{TextInput, ValidationBinding};
use leptos::prelude::*;

#[component]
pub(crate) fn FormFields(
    #[prop(default = "")] class: &'static str,
    #[prop(into)] disabled: Signal<bool>,
    children: Children,
) -> impl IntoView {
    view! {
        <fieldset class=format!("management-form {class}") disabled=move || disabled.get()>
            {children()}
        </fieldset>
    }
}

#[component]
pub(crate) fn Field(
    #[prop(into)] label: Signal<String>,
    #[prop(default = false)] checkbox: bool,
    children: Children,
) -> impl IntoView {
    view! {
        <label class="form-field" class:checkbox-label=checkbox>
            {move || label.get()}
            {children()}
        </label>
    }
}

/// Checkboxes that form one answer, with a shared label and validation message.
#[component]
pub(crate) fn OptionGroup(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] validation_field: String,
    children: Children,
) -> impl IntoView {
    let binding = ValidationBinding::new(validation_field);
    let node = NodeRef::<leptos::html::Fieldset>::new();
    binding.register(Callback::new(move |()| {
        if let Some(node) = node.get() {
            let _ = node.focus();
        }
    }));
    view! {
        <fieldset
            node_ref=node
            class="option-group"
            tabindex="-1"
            aria-describedby=move || binding.described_by()
            on:change=move |_| {
                binding.edited();
                binding.touched();
            }
        >
            <legend>{move || label.get()}</legend>
            <div class="option-group-items">{children()}</div>
            {binding.view()}
        </fieldset>
    }
}

#[component]
pub(crate) fn TextField(
    #[prop(into)] label: Signal<String>,
    #[prop(into)] value: Signal<String>,
    #[prop(into)] on_input: Callback<String>,
    #[prop(into, optional)] validation_field: String,
    #[prop(default = "text")] input_type: &'static str,
    #[prop(default = "")] id: &'static str,
    #[prop(default = "")] name: &'static str,
    #[prop(default = "")] autocomplete: &'static str,
) -> impl IntoView {
    view! {
        <Field label=label>
            <TextInput
                validation_field=validation_field
                id=id
                name=name
                input_type=input_type
                autocomplete=autocomplete
                value=value
                on_input=move |event| on_input.run(event_target_value(&event))
            />
        </Field>
    }
}

#[component]
pub(crate) fn SecretField(
    #[prop(default = true)] required: bool,
    #[prop(into, optional)] validation_field: String,
    #[prop(into)] label: Signal<String>,
    #[prop(into)] saved_hint: Signal<String>,
    #[prop(into)] has_saved_value: Signal<bool>,
    #[prop(into)] value: Signal<String>,
    on_input: Callback<String>,
) -> impl IntoView {
    view! {
        <Field label=label>
            <TextInput
                validation_field=validation_field
                input_type="password"
                autocomplete="new-password"
                required=Signal::derive(move || required && !has_saved_value.get())
                value=Signal::derive(move || value.get())
                on_input=move |event| on_input.run(event_target_value(&event))
            />
            <Show when=move || has_saved_value.get()>
                <small>{move || saved_hint.get()}</small>
            </Show>
        </Field>
    }
}
