# station

El backend de la Control Station de Hyperloop UPV: escucha a las placas del
pod, decodifica sus paquetes, los reenvía a los frontends y guarda un
registro en disco. Construido sobre [`software-core`](../core/README.md).

Ver [`../../ARCHITECTURE.md`](../../ARCHITECTURE.md) para el diseño completo.

## Arrancar

```sh
cargo run -p station -- --config ./dev-config.toml
```

*(Pendiente: crear `dev-config.toml` y `config.toml`, portados de
`backend_old/cmd/`.)*

Mientras tanto, `src/main.rs` descarga el ADJ, escucha en el puerto UDP y
pasa lo que llega por `event` a dos sustitutos de `logging` y `pipeline`:
`cargo run -p station --release`. Ver
[`../../readme-demo.md`](../../readme-demo.md).

`event`, la comunicación entre los módulos de station, está documentado en
[`src/event/README.md`](src/event/README.md).

