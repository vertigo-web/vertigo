use vertigo::{ClickEvent, Value, bind, component, dom};

use crate::app::route::Route;

#[component]
pub fn SvgDemo() {
    let clicked = Value::new("Click the picture".to_string());
    let on_click = bind!(clicked, |event: ClickEvent| {
        clicked.set(match event.position {
            Some(at) => format!(
                "Clicked at {:.0}, {:.0} of {:.0} × {:.0}",
                at.x, at.y, at.element_width, at.element_height
            ),
            None => "Clicked without a pointer".to_string(),
        });
    });

    dom! {
        <div>
            <svg width="100" height="200" on_click={on_click}>
                <g>
                    <path d="M10 10 L90 10 L90 90 L10 90 Z" fill="none" stroke="black" stroke-width="3" />
                    <circle cx="50" cy="50" r="40" stroke="black" stroke-width="3" fill="red" />
                </g>
                <a href="https://vertigo.znoj.pl">
                    <title>"Go to vertigo.znoj.pl"</title>
                    <path d="M10 100 L90 100 L90 140 L10 140 Z" fill="none" stroke="black" stroke-width="3" />
                    <text x="10" y="130" fill="black">"Link in SVG"</text>
                </a>
                <a href={Route::Paint.to_string()}>
                    <title>"Go to the Paint tab"</title>
                    <path d="M10 150 L90 150 L90 190 L10 190 Z" fill="none" stroke="black" stroke-width="3" />
                    <text x="10" y="180" fill="black">"Link in app"</text>
                </a>
            </svg>
            <p>
                "The area of the circle: "
                <math><mi>"π"</mi><msup><mi>"r"</mi><mn>"2"</mn></msup></math>
            </p>
            <p>{clicked}</p>
        </div>
    }
}
