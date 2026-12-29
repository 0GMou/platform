# Desarrollo

[English](development.md) · [Guía](README.es.md)

## Compilar

Requiere Git, [Rust](https://www.rust-lang.org/tools/install) con rustup, que descarga la versión de `rust-toolchain.toml`, y un compilador de C. En Windows es el de las Build Tools de Visual Studio, que ofrece el instalador de Rust; en Debian y Ubuntu, `sudo apt install build-essential gcc-mingw-w64-x86-64`, donde lo segundo es para el programa que va dentro de las máquinas con Windows.

```sh
git clone https://github.com/0GMou/platform
cd platform
cargo run --release
```

La primera vez tarda unos minutos. El programa queda en `target/release/` y se puede abrir desde ahí. Para desarrollar basta `cargo run`, que compila más rápido.

## Carpetas

| Carpeta | Contenido |
| --- | --- |
| `src/engine/` | Valores de las variables y corrección |
| `src/exam/` | Intentos de los simulacros y su nota |
| `src/labs/` | Laboratorios. Cada entorno (`hyperv/`, `kvm/`, `container/`, `proxmox/`, `cml/`, `oci/`, `aws/`) es una carpeta que implementa `provider.rs` |
| `src/aws/`, `src/oci/` | Peticiones firmadas a las nubes de Amazon y Oracle |
| `src/system/` | Reloj por encima de las demás ventanas, corte de internet y almacén de las claves |
| `guest/` | Programa que responde desde dentro de cada máquina |
| `src/catalog/` | Catálogos vinculados |
| `src/store/` | Datos del alumno |
| `src/program/` | Lo que hace el programa cada vez que se inicia. `src/main.rs` solo lo llama |
| `src/routes.rs` | Lo que la aplicación responde a su página |
| `installer/` | Instaladores de Windows y Linux, el paquete para la Microsoft Store y sus pruebas |
| `crates/` | Librerías propias, una por cada pieza que no necesita nada de la aplicación: discos de máquinas, servidor web, lector de XML… Cada una tiene sus pruebas y se puede sustituir sin tocar el resto |
| `web/` | Interfaz. Cada archivo de `web/js/modules/` es una parte que solo aparece cuando una certificación la usa |
| `web/locales/` | Un archivo por idioma. Añadir un archivo añade el idioma |
| `brand/` | Nombre, logo, colores y tipografía. Cambiar la marca solo requiere esta carpeta |
| `docs/presentation/` | Los paneles de los README, también los del estándar y el catálogo, y los dibujos de la guía. `perl docs/presentation/draw.pl` los dibuja con el nombre, los colores y las palabras de la aplicación. `fall.pl` calcula cómo se desmorona la máquina y `pack.pl`, cómo sale la aplicación de su caja |

## Pruebas

`cargo test --workspace` necesita un catálogo de pruebas, que es otro repositorio, y si no lo encuentra dice de dónde descargarlo. Usa máquinas que solo existen en memoria.

Entre ellas, `cargo test --test page` recorre la página en un navegador sin ventana, y falla con cualquier error de su consola y con cualquier función de `web/js/` que nadie use. Necesita Chrome, Chromium o Edge; si está en otro sitio, `TEST_BROWSER` tiene su ruta. Con `WALK=exercise` solo hace ese recorrido, y si algo falla deja una imagen de la pantalla.

Estas otras solo se ejecutan si se piden, y lo que está en `servers/` es de ese mismo repositorio:

| Prueba | Qué usa |
| --- | --- |
| `cargo test --test real -- --ignored --nocapture` | Máquinas reales, en Hyper-V o en KVM. Son las mismas pruebas en los dos, y KVM tiene alguna más suya |
| `cargo test --test containers -- --ignored --nocapture` | Contenedores reales, con Podman o Docker |
| `cargo test --test proxmox -- --ignored --nocapture --test-threads=1` | Un servidor Proxmox VE, con las variables que dice `servers/proxmox/start.sh .`. Ese script crea uno en Docker |
| `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored --test-threads=1` | Algo que se comporta como Cisco Modeling Labs, con routers FRR reales. Lo enciende `sudo python3 servers/cml/server.py <carpeta> 9443`, en Linux |
| `cargo test --test cloud -- --ignored` | Algo que se comporta como AWS, sin máquinas. Lo enciende `servers/cloud/start.sh`, y `MOTO` tiene su dirección |
| `cargo test --test aws -- --ignored --nocapture --test-threads=1` | Lo mismo con máquinas reales de QEMU. No demuestran que Amazon admita lo que se le pide |
| `cargo test --test oracle -- --ignored` | Algo que se comporta como Oracle Cloud, sin máquinas. Lo enciende el mismo script, y `ORACLE` tiene su dirección |
| `cargo test --test ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life` | Lo mismo con máquinas reales de QEMU, que emula el procesador Arm y es lento. `servers/cloud/oracle.py` dice cómo encenderlo |
| `cargo test --test leftovers -- --ignored --nocapture` | Borra lo que las pruebas hayan dejado en cuentas reales, como dice lo que sigue |
| `cargo test --test cut -- --ignored` | Deja el equipo sin internet un momento. Necesita ser administrador en Windows, y `sudo` sin contraseña en Linux |

Las cuatro pruebas de AWS y Oracle Cloud también se ejecutan contra cuentas reales, que es lo único que demuestra que la nube admite lo que se le pide. `REAL_ACCOUNTS` es la carpeta de datos de una aplicación conectada a ellas, abierta con `--folder`, y entonces no hacen falta ni `MOTO` ni `ORACLE`:

- Crean máquinas que gastan el saldo de la cuenta. Solo una prueba a la vez crea cosas, lo que crea se borra al final, y `leftovers` borra lo que haya dejado una prueba parada a medias.
- `REAL_REGIONS` dice en qué regiones de AWS, separadas por comas, cuando no es la de la conexión. Cada una tiene sus propios límites de máquinas, redes y direcciones, así que caben a la vez pruebas en regiones distintas, cada una con su `TEST_FOLDER`. Las pruebas usan la primera, y `leftovers` las limpia todas.
- Lo que no se le puede pedir a una nube real, como un error suyo, no se prueba, y la prueba lo dice.
- Las pruebas que cortan la conexión necesitan `HTTPS_PROXY=http://127.0.0.1:<puerto libre>`. Esa dirección la atiende la propia prueba, y solo se corta su conexión.
