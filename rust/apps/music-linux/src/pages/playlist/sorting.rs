use super::*;

pub(super) fn button(env: &Env, playlist: Rc<RefCell<PlaylistRef>>, shown: Shown) -> gtk::MenuButton {
    let app = env.app.clone();
    menus::menu_button("view-sort-ascending-symbolic", &["flat"], "Sort Songs", move || {
        let has_dates = shown.borrow().as_ref().is_some_and(|loaded| loaded.has_dates);
        let id = playlist.borrow().id.clone();
        let order = app.song_order(&id);
        let (app, shown) = (app.clone(), shown.clone());
        let choose = Rc::new(move |order: SongOrder| {
            app.set_song_order(&id, order);
            let rearrange = shown.borrow().as_ref().map(|loaded| loaded.rearrange.clone());
            if let Some(rearrange) = rearrange {
                rearrange();
            }
        });
        let sorts = SongSort::ALL
            .iter()
            .filter(|sort| **sort != SongSort::Added || has_dates)
            .map(|sort| (sort.raw().to_string(), sort.title().to_string()))
            .collect();
        let by = choose.clone();
        let mut sections = vec![vec![menus::choice("Sort By", sorts, order.by.raw(), move |raw| {
            if let Some(sort) = SongSort::from_raw(&raw) {
                by(SongOrder {
                    by: sort,
                    reversed: false,
                });
            }
        })]];
        if let Some(directions) = order.by.directions() {
            let ways = ["", "-"].iter().zip(directions);
            sections.push(vec![menus::choice(
                "",
                ways.map(|(way, title)| (way.to_string(), title.to_string())).collect(),
                if order.reversed { "-" } else { "" },
                move |way| {
                    choose(SongOrder {
                        by: order.by,
                        reversed: way == "-",
                    });
                },
            )]);
        }
        sections
    })
}
