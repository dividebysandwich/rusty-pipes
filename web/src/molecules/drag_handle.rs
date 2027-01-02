//! Moves an entry of a list by dragging its handle, or with the arrow keys on it.

use crate::atoms::button::{Button, Size, Variant};
use leptos::ev;
use leptos::prelude::*;
use lucide_leptos::Menu;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

/// A list entry and where it was when the drag began.
#[derive(Clone)]
struct Place {
    element: HtmlElement,
    /// The middle.
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Clone)]
struct Drag {
    places: Vec<Place>,
    from: usize,
    to: usize,
    start: (f64, f64),
    /// Side by side instead of one below the other.
    is_row: bool,
}

/// The entry with the handle and its neighbours, and its place among them.
fn list_places(handle: &Element) -> Option<(Vec<Place>, usize)> {
    let own = handle.closest("li").ok()??;
    let mut next = own.parent_element()?.first_element_child();
    let mut places = Vec::new();
    let mut from = None;
    while let Some(element) = next {
        next = element.next_element_sibling();
        if element == own {
            from = Some(places.len());
        }
        let rect = element.get_bounding_client_rect();
        places.push(Place {
            element: element.dyn_into().ok()?,
            x: rect.x() + rect.width() / 2.0,
            y: rect.y() + rect.height() / 2.0,
            width: rect.width(),
            height: rect.height(),
        });
    }
    Some((places, from?))
}

/// The entry that is nearest to the middle of the dragged one.
fn nearest(middles: impl Iterator<Item = f64>, middle: f64) -> usize {
    let distances = middles.map(|other| (other - middle).abs()).enumerate();
    let nearest = distances.min_by(|(_, a), (_, b)| a.total_cmp(b));
    nearest.map_or(0, |(index, _)| index)
}

impl Drag {
    fn move_to(&mut self, x: f64, y: f64) {
        let own = &self.places[self.from];
        let (by, size) = match self.is_row {
            true => (x - self.start.0, own.width),
            false => (y - self.start.1, own.height),
        };
        let middle = |place: &Place| if self.is_row { place.x } else { place.y };
        self.to = nearest(self.places.iter().map(middle), middle(own) + by);
        for (index, place) in self.places.iter().enumerate() {
            let by = match index {
                _ if index == self.from => by,
                _ if (self.from + 1..=self.to).contains(&index) => -size,
                _ if (self.to..self.from).contains(&index) => size,
                _ => 0.0,
            };
            let axis = if self.is_row { 'X' } else { 'Y' };
            let style = place.element.style();
            let _ = style.set_property("transform", &format!("translate{axis}({by}px)"));
            if index == self.from {
                let _ = place.element.set_attribute("data-dragged", "");
            } else {
                let _ = style.set_property("transition", "transform 150ms");
            }
        }
    }

    fn end(&self) {
        for place in &self.places {
            let _ = place.element.style().remove_property("transform");
            let _ = place.element.style().remove_property("transition");
            let _ = place.element.remove_attribute("data-dragged");
        }
    }
}

/// `on_move` gets the place of the entry and the one it is moved to. The entry has to be a list
/// item, next to nothing but the others.
#[component]
pub fn DragHandle(
    /// Of the handle. Stays the same wherever the entry is.
    id: String,
    #[prop(into)] label: String,
    #[prop(into)] name: Signal<String>,
    on_move: Callback<(usize, usize)>,
) -> impl IntoView {
    let drag = StoredValue::new_local(None::<Drag>);
    let id = StoredValue::new(id);
    let handle_of = |event: &ev::Event| {
        let target = event.current_target();
        target.and_then(|target| target.dyn_into::<Element>().ok())
    };
    let begin = move |event: ev::PointerEvent| {
        let Some(handle) = handle_of(&event).filter(|_| event.button() == 0) else {
            return;
        };
        let Some((places, from)) = list_places(&handle) else {
            return;
        };
        let _ = handle.set_pointer_capture(event.pointer_id());
        let is_row = places.len() > 1 && places[1].x > places[0].x + places[0].width / 2.0;
        drag.set_value(Some(Drag {
            places,
            from,
            to: from,
            start: (event.client_x().into(), event.client_y().into()),
            is_row,
        }));
    };
    let go_on = move |event: ev::PointerEvent| {
        drag.update_value(|drag| {
            if let Some(drag) = drag {
                drag.move_to(event.client_x().into(), event.client_y().into());
            }
        });
    };
    let finish = move |is_wanted: bool| {
        let Some(drag) = drag.try_update_value(Option::take).flatten() else {
            return;
        };
        drag.end();
        if is_wanted && drag.from != drag.to {
            on_move.run((drag.from, drag.to));
        }
    };
    let press = move |event: ev::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowUp" | "ArrowLeft" => -1,
            "ArrowDown" | "ArrowRight" => 1,
            "Escape" => {
                if drag.with_value(Option::is_some) {
                    // It only ends the drag, not the dialog around it
                    event.stop_propagation();
                }
                return finish(false);
            }
            _ => return,
        };
        event.prevent_default();
        let Some((places, from)) = handle_of(&event).and_then(|handle| list_places(&handle)) else {
            return;
        };
        let Some(to) = from
            .checked_add_signed(step)
            .filter(|to| *to < places.len())
        else {
            return;
        };
        let id = id.get_value();
        on_move.run((from, to));
        // The list is drawn again, but the next press is for the same entry
        request_animation_frame(move || {
            let handle = document().get_element_by_id(&id);
            if let Some(handle) = handle.and_then(|handle| handle.dyn_into::<HtmlElement>().ok()) {
                let _ = handle.focus();
            }
        });
    };
    on_cleanup(move || finish(false));
    let title = label.clone();
    view! {
        <Button
            variant=Variant::Ghost
            size=Size::Icon
            class="cursor-grab touch-none active:cursor-grabbing"
            attr:id=id.get_value()
            attr:data-handle=""
            attr:title=title
            attr:aria-label=move || format!("{label}: {}", name.get())
            on:pointerdown=begin
            on:pointermove=go_on
            on:pointerup=move |_| finish(true)
            on:pointercancel=move |_| finish(false)
            on:keydown=press
        >
            <Menu size=18 />
        </Button>
    }
}

/// The list after an entry was moved to another place.
pub fn move_entry<T>(mut list: Vec<T>, from: usize, to: usize) -> Vec<T> {
    let entry = list.remove(from);
    list.insert(to, entry);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_go_to_the_nearest_place() {
        let middles = [50.0, 150.0, 250.0];
        let at = |middle| nearest(middles.into_iter(), middle);
        assert_eq!([-500.0, 90.0, 110.0, 900.0].map(at), [0, 0, 1, 2]);
        assert_eq!(move_entry(vec!['a', 'b', 'c'], 0, 2), ['b', 'c', 'a']);
        assert_eq!(move_entry(vec!['a', 'b', 'c'], 2, 0), ['c', 'a', 'b']);
    }
}
