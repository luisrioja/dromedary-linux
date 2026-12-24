//! A grid with as many equal columns as fit, like SwiftUI's `GridItem(.adaptive(minimum:maximum:))`.

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;
use std::cell::Cell;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct AdaptiveLayout {
        pub minimum: Cell<i32>,
        pub maximum: Cell<i32>,
        pub spacing: Cell<(i32, i32)>,
        /// Show only the children that fit in the first row.
        pub single_row: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AdaptiveLayout {
        const NAME: &'static str = "DromedaryAdaptiveLayout";
        type Type = super::AdaptiveLayout;
        type ParentType = gtk::LayoutManager;
    }

    impl ObjectImpl for AdaptiveLayout {}

    impl LayoutManagerImpl for AdaptiveLayout {
        fn request_mode(&self, _: &gtk::Widget) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, widget: &gtk::Widget, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                return (self.minimum.get(), self.minimum.get(), -1, -1);
            }
            let children = visible_children(widget);
            let (columns, width) = self.columns(for_size.max(self.minimum.get()), children.len());
            let rows = self.rows(&children, columns);
            let height: i32 = rows.iter().map(|row| row_height(row, width)).sum();
            let total = height + self.spacing.get().1 * (rows.len().max(1) as i32 - 1);
            (total, total, -1, -1)
        }

        fn allocate(&self, widget: &gtk::Widget, width: i32, _: i32, _: i32) {
            let children = visible_children(widget);
            let (columns, side) = self.columns(width, children.len());
            let (horizontal, vertical) = self.spacing.get();
            let rtl = widget.direction() == gtk::TextDirection::Rtl;
            let mut y = 0;
            for row in self.rows(&children, columns) {
                let height = row_height(row, side);
                for (index, child) in row.iter().enumerate() {
                    let x = index as i32 * (side + horizontal);
                    child.set_child_visible(true);
                    child.size_allocate(&gtk::Allocation::new(if rtl { width - x - side } else { x }, y, side, height), -1);
                }
                y += height + vertical;
            }
            if self.single_row.get() {
                children.iter().skip(columns).for_each(|child| child.set_child_visible(false));
            }
        }
    }

    impl AdaptiveLayout {
        fn columns(&self, width: i32, count: usize) -> (usize, i32) {
            let spacing = self.spacing.get().0;
            let fit = ((width + spacing) / (self.minimum.get() + spacing)).max(1);
            // A single row shares the width among what it has; a grid keeps its columns even when half empty.
            let columns = if self.single_row.get() { fit.min(count.max(1) as i32) } else { fit };
            let share = (width - spacing * (columns - 1)) / columns;
            // The only card of a narrow window fills it.
            let maximum = if self.single_row.get() && fit == 1 { i32::MAX } else { self.maximum.get() };
            (columns as usize, share.min(maximum).max(1))
        }

        fn rows<'a>(&self, children: &'a [gtk::Widget], columns: usize) -> Vec<&'a [gtk::Widget]> {
            children.chunks(columns).take(if self.single_row.get() { 1 } else { usize::MAX }).collect()
        }
    }

    fn row_height(row: &[gtk::Widget], width: i32) -> i32 {
        row.iter().map(|child| child.measure(gtk::Orientation::Vertical, width).1).max().unwrap_or(0)
    }

    fn visible_children(widget: &gtk::Widget) -> Vec<gtk::Widget> {
        std::iter::successors(widget.first_child(), |child| child.next_sibling()).filter(|child| child.should_layout()).collect()
    }
}

glib::wrapper! {
    pub struct AdaptiveLayout(ObjectSubclass<imp::AdaptiveLayout>) @extends gtk::LayoutManager;
}

fn build(minimum: i32, maximum: i32, spacing: (i32, i32), single_row: bool) -> gtk::Box {
    let layout: AdaptiveLayout = glib::Object::new();
    let imp = layout.imp();
    imp.minimum.set(minimum);
    imp.maximum.set(maximum);
    imp.spacing.set(spacing);
    imp.single_row.set(single_row);
    let grid = super::column(0);
    grid.set_layout_manager(Some(layout));
    grid
}

pub fn adaptive(minimum: i32, maximum: i32, horizontal: i32, vertical: i32) -> gtk::Box {
    build(minimum, maximum, (horizontal, vertical), false)
}

/// One row with the first children, as many as fit.
pub fn single_row(minimum: i32, maximum: i32, spacing: i32) -> gtk::Box {
    build(minimum, maximum, (spacing, 0), true)
}
