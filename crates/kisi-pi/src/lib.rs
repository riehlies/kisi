//! kisi-pi: power integrity.
//!
//! * `pi`   – DC IR drop on a rasterised multi-layer copper network, rails from fields
//! * `tree` – regulator chains and power balance
//! * `supply` – rails fed by several elements: shared currents, the switch between alternative sources
//! * `chain` – the supply path of every load: DC voltage through the rails' copper and the pass elements
//! * `pdn`  – AC impedance of a rail (lumped model and plane grid model)
//! * `pdn_ic` – PDN seen from every IC: AC grid over all layers, capacitor loop inductances, targets, recommendations
//! * `losses` – ground return, losses per part / rail / layer, loss map, power flow
//! * `field_syntax` – net names in the power fields (quoting of names with spaces)
//! * `series`, `isolation` – series parts (a bead under its DC current), transfer impedance through them
//! * `quantity` – numbers in the power fields (finite, in range, SI prefixes)
//! * `thermal` – steady-state temperature of the board and the parts from the losses, IR drop at temperature

pub use kisi_board::{board, geom, load_pcb, num, package};

pub mod cavity_modal;
pub mod chain;
mod copper;
pub mod field_syntax;
pub mod isolation;
pub mod losses;
pub mod pdn;
pub mod pdn_ic;
pub mod pi;
pub mod quantity;
pub mod series;
pub mod supply;
pub mod thermal;
pub mod tree;
