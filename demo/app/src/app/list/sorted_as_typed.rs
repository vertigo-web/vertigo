//! A list sorted by a field of its rows, so a row moves while it is being typed into.
//!
//! `render_list` moves the nodes of a row instead of drawing it again, and a browser with
//! `moveBefore` keeps what it knows of a node that is moved: the focus stays in the field, with
//! the caret where it was, the dot goes on blinking, and the games stay scrolled.

use std::cmp::Reverse;

use vertigo::{Computed, Value, bind, component, css, dom, render::render_list, transaction};

#[derive(Clone, PartialEq)]
struct Player {
    name: &'static str,
    score: Value<String>,
}

#[component]
pub fn SortedAsTyped() {
    let players = [("Ann", "30"), ("Bob", "20"), ("Eve", "10")].map(|(name, score)| Player {
        name,
        score: Value::new(score.to_string()),
    });

    let sorted = Computed::from(move |context| {
        let mut players = players.to_vec();
        players.sort_by_key(|player| {
            let score = player.score.get(context).trim().parse::<i64>();
            Reverse(score.unwrap_or(0))
        });
        players
    });

    let rows = render_list(
        sorted,
        |player| player.name,
        |player| {
            // The same for as long as the row is there, only the score in it changes
            let Player { name, score } = transaction(|context| player.get(context));
            let on_input = bind!(score, |text| score.set(text));
            let games = (1..=9).map(|n| dom! { <div>"Game " {n}</div> });

            // The flexbox is inside the row: a row that is one itself has no number
            dom! {
                <li>
                    <div css={css! {"
                        display: flex;
                        align-items: center;
                        gap: 10px;
                        padding: 5px;
                        border: 1px solid #eee;
                    "}}>
                        <span css={css! {"
                            width: 10px;
                            height: 10px;
                            border-radius: 50%;
                            background-color: green;
                            animation: 2s infinite ease-in-out {
                                50% { opacity: 0.2; }
                            };
                        "}} />
                        <label css={css! {"flex: 1;"}}>
                            {name}
                            " "
                            <input
                                css={css! {"width: 80px; padding: 5px;"}}
                                inputmode="numeric"
                                value={score}
                                on_input={on_input}
                            />
                        </label>
                        <div css={css! {"width: 120px; height: 50px; overflow-y: auto;"}}>
                            {..games}
                        </div>
                    </div>
                </li>
            }
        },
    );

    // The numbers, which the Tailwind preflight of the demo takes off every list
    let css_list = css! {"
        list-style: decimal;
        padding-left: 30px;
    "};

    dom! {
        <div css={css! {"padding: 0 20px 20px 20px;"}}>
            <h3>"Sorted as you type"</h3>
            <p>"Give Eve more points than the others: her row moves up, and the typing goes on in it."</p>
            <ol css={css_list}>
                {rows}
            </ol>
        </div>
    }
}
