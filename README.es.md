# Plataforma

[English](README.md)

Plataforma local de aprendizaje práctico, para un solo usuario. Lee certificaciones (cursos completos descritos en archivos de texto), prepara laboratorios reales en tu propio equipo, en tu servidor o en tu cuenta en la nube y corrige el resultado automáticamente.

**Estado:** versión 1.0. Tiene teoría, tests, progreso, copias de seguridad, ejercicios en laboratorios de varias máquinas virtuales o contenedores, en este equipo o en otros, y simulacros de examen, en español e inglés.

## Usar

1. Descarga la [última versión](https://github.com/0GMou/platform/releases/latest). En Windows, abre `platform-windows-x86-64.msi`. En Linux, descomprime `platform-linux-x86-64.tar.gz` y ejecuta su `install.sh`. Al abrir la aplicación, aparece en el navegador y se cierra con su última pestaña.
2. En **Catálogo**, vincula un repositorio de certificaciones e instala una. Después funciona sin internet.

**Si Windows no abre el programa.** Todavía no está firmado, así que Windows puede avisar de que no lo conoce y dejarte elegir «Ejecutar de todas formas». Si el equipo tiene activado el Control inteligente de aplicaciones de Windows 11, puede bloquearlo sin darte esa opción, aunque lo hayas compilado tú.

| Sistema | Carpeta de los datos |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

**Para desinstalarla,** elige antes **Ajustes**, **Borrar todo**: borra los laboratorios de este equipo, de tu servidor y de la nube, y después todo lo demás. Si fue la aplicación la que dio a tu usuario el permiso para usar Hyper-V, también se lo quita, y Windows te lo pregunta. Si solo quitas el programa, tu progreso se queda en la carpeta de los datos, y las máquinas de tus laboratorios donde están. `platform --erase` hace lo mismo sin abrirla.

Qué envía y a quién está en [Privacidad](PRIVACY.es.md).

### Laboratorios

Cada ejercicio usa el entorno que necesita, y cada laboratorio se queda en el suyo:

| Entorno | Sistema | Requisitos |
| --- | --- | --- |
| Hyper-V | Windows, salvo la edición Home | Los de abajo |
| KVM | Linux de 64 bits (x86-64) | QEMU 7.2 o posterior, su firmware UEFI y OpenSSH |
| Contenedores | Windows y Linux | Podman o Docker |
| Proxmox | Cualquiera | Un servidor con Proxmox VE 9 o posterior. Desde la 9.1 para los ejercicios con solo una consola o con Windows |
| Cisco Modeling Labs | Cualquiera | El tuyo, versión 2.11 o posterior, o el que instala la aplicación en Hyper-V o KVM. Basta con la edición gratuita. Solo para equipos de red |
| Oracle Cloud | Cualquiera | Una cuenta. Solo se usa lo que tiene gratis, con máquinas Arm |
| AWS | Cualquiera | Una cuenta. Amazon te cobra lo que usen los laboratorios |

**Hyper-V.** La aplicación lo prepara si quieres, con un botón que aparece cuando un laboratorio lo necesita. A mano se hace una sola vez, en PowerShell **como administrador**:

1. Activa Hyper-V: `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`
2. Permite que tu usuario lo use: `Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME`. Es un permiso amplio: los programas que abras podrán manejar máquinas virtuales y discos casi como un administrador
3. Reinicia el equipo.

**KVM.** Se prepara una sola vez, y la virtualización debe estar activada en la BIOS:

1. Instala QEMU. En Debian y Ubuntu: `sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client`
2. Permite que tu usuario lo use: `sudo usermod -aG kvm $USER`
3. Carga ahora y en cada arranque el canal con las máquinas: `echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock`
4. Cierra la sesión y vuelve a entrar.

La aplicación no necesita ser administradora. Al empezar un ejercicio descarga la imagen del sistema (solo una vez), crea las máquinas y las redes del laboratorio y te da la orden para entrar desde tu propio terminal. Al corregir mira cómo han quedado las máquinas, sin usar su red. Al borrar un laboratorio se borran sus máquinas, sus discos y sus redes, y nada más. Si la aplicación se cierra, sus máquinas se guardan y dejan de consumir memoria; se puede cambiar en **Ajustes**.

Puede haber varios laboratorios encendidos a la vez:

- **Memoria:** cada máquina recibe hasta lo ideal que declara su certificación y nunca menos que el mínimo. Si otro laboratorio la necesita, ceden la que no usan. Si aun así no cabe, no se enciende: la aplicación dice cuánta falta y te deja elegir cuál guardar. En **Ajustes** eliges cuánta queda siempre libre para el equipo.
- **Red:** cada laboratorio tiene sus propias redes, separadas de las demás. Si la certificación pide internet, sus máquinas salen sin ver otros laboratorios, este equipo ni tu red, salvo para pedirle a este equipo su dirección y los nombres de internet. En Hyper-V lo hacen por la red `Default Switch`, y en KVM por la propia aplicación. No se crea ni cambia ninguna red NAT ni el cortafuegos.

Algunos ejercicios también comprueban qué programas usas. Solo entonces, y avisándote antes, las máquinas apuntan los que ejecutas, con todo lo que escribes detrás de su nombre. Ese registro no sale del laboratorio y se borra con él.

Algunos ejercicios dejan una máquina que no arranca o a la que nadie puede entrar. En ellos solo tienes su **consola**: lo que mostraría su pantalla desde que se enciende, con el menú de arranque, en tu propio terminal y con la orden que te da la página. Hay consola en Hyper-V, KVM y Proxmox.

Un **contenedor** arranca en un momento y ocupa muy poco, pero no es una máquina completa:

- No tiene servicios del sistema, discos propios ni registro de los programas que usas. Un ejercicio que los necesite pide una máquina.
- Al guardarlo o volver a un punto conserva sus archivos, pero no lo que estaba en marcha. Por eso no sirve para los simulacros.
- Solo puede tener internet en Linux con Podman, `ip` y `nsenter`, porque con Docker vería tu red.
- Con Docker, dos laboratorios no pueden usar las mismas direcciones a la vez.

**Proxmox**, **Cisco Modeling Labs**, **Oracle Cloud** y **AWS** se conectan en **Servidores y nube**, que dice paso a paso qué hacer. En Linux la clave necesita un almacén de credenciales como GNOME Keyring o KWallet, y `secret-tool`.

- **Claves:** solo están en el almacén de credenciales del sistema. No están en las copias de seguridad ni en los registros, y ninguna certificación las recibe. Las de Proxmox y Oracle Cloud solo gestionan lo que has preparado para los laboratorios.
- **Elección:** primero se usa este equipo, después tu servidor, y la nube solo si nada más puede hacer el ejercicio. En la misma página puedes elegir otro orden.
- **Coste:** antes de crear máquinas de pago ves lo que cuestan en tu región, encendidas y apagadas, y no se crea nada hasta que lo aceptas. Si la certificación crea algo más en tu cuenta, lo ves entero antes, pero su precio no se puede saber: míralo en la página de Amazon. Si al rehacer un laboratorio cambia algo o sube el precio, se vuelve a preguntar. No hay tope de gasto, así que usa una cuenta solo para los laboratorios. Lo que sigue costando está siempre a la vista en la barra de arriba.
- **Gratis en Oracle Cloud:** 2 procesadores, 12 GB de memoria, 200 GB de disco y 5 copias de disco, entre todos los laboratorios y todo lo demás que haya en la cuenta. Antes de crear o encender algo pregunta a la nube cuánto está ocupado, y lo que no cabe no se crea. Un laboratorio apagado sigue contando hasta que lo borras. Los laboratorios que necesitan más, o una máquina en dos redes, dicen por qué no pueden hacerse ahí. No sabe lo que la cuenta gastó antes en el mes: las horas gratuitas son para 2 procesadores encendidos todo el tiempo.
- **Apagado:** las máquinas de la nube se apagan siempre al cerrar la aplicación. Si este equipo deja de responder, se apagan solas a la media hora, y las de Proxmox a las cuatro horas. Oracle Cloud sigue contando como encendida una máquina que se apagó sola, hasta que vuelves a abrir la aplicación y esta la detiene. En AWS se siguen cobrando los discos hasta que borras el laboratorio y, si la máquina se apagó sola, también su dirección IP hasta que vuelves a abrir la aplicación. Una máquina que se ha quedado colgada no puede apagarse sola: si este equipo se estropea con un laboratorio de AWS encendido, mira la consola de Amazon.
- **Borrado:** todo se apunta antes de crearlo y lleva la marca de su laboratorio, y solo se borra eso. Si no hay conexión, se intenta de nuevo hasta conseguirlo, también después de cerrar la aplicación a la fuerza. Lo que lleva la marca pero no es de ningún laboratorio de este equipo se muestra para que puedas borrarlo.

**Los equipos de red** funcionan en tu Cisco Modeling Labs, porque la licencia de Cisco solo permite usar ahí sus imágenes. La aplicación no descarga ninguna ni se las da a nadie. Puede instalarlo en este equipo a partir de los dos archivos que descargas de Cisco: crea una máquina virtual con 8 GB de memoria, la enciende cuando un laboratorio la necesita y la apaga después.

- **Consolas:** se entra en cada equipo por su consola, con una orden para tu terminal. Mientras la aplicación corrige un ejercicio usa esa consola, y después te la devuelve.
- **Puntos:** el simulador no guarda la memoria de un equipo. Al guardar un laboratorio o volver a un punto, cada equipo arranca con la configuración que tenía.
- **Límite:** la edición gratuita enciende 5 equipos a la vez, y los tuyos cuentan.

**Probado con Cisco Modeling Labs Free 2.11**, instalado por la aplicación en Hyper-V, con routers `iol-xe`, conmutadores `ioll2-xe` y ordenadores `alpine`. En KVM, en un servidor tuyo o con otros equipos, solo se ha probado con algo que se comporta como él.

Algunos ejercicios se hacen en tu propia cuenta de AWS: creas en ella lo que piden. La aplicación te da una clave que dura una hora y solo puede gestionar esos tipos de recursos, y apunta lo que aparece mientras el laboratorio está abierto. Eso es lo que borra al final. Si algo apareció mientras no miraba, o no es tuyo, lo dices antes de que se borre nada. Si en la región ya hay algo que funciona, o puede funcionar, con un rol y es de un tipo que la clave puede cambiar, el laboratorio no se abre: con ella se podrían usar los permisos de ese rol. Por lo mismo, no crees algo así por tu cuenta mientras está abierto.

En la nube, una máquina guardada conserva sus archivos pero no lo que estaba en marcha, así que no hay simulacros en ella.

**Todavía sin probar en un servidor físico:** Proxmox VE solo se ha probado en un servidor creado para las pruebas, dentro de un contenedor. Si algo no funciona en el tuyo, abre una incidencia.

**AWS y Oracle Cloud, probados en cuentas reales:** una de AWS en Irlanda y una de Oracle Cloud en Madrid, desde Windows. Crear, entrar, corregir, volver a un punto, apagar, encender y borrar, también cerrando la aplicación a la fuerza a mitad, sin dejar nada en la cuenta. Varias máquinas a la vez en Oracle Cloud, otras regiones, conectarse desde Linux y los laboratorios con máquinas y recursos de la cuenta a la vez solo se han probado con algo que se comporta como ellas.

**Windows.** Los ejercicios con Windows piden la ISO que diga la certificación, que se elige en «Imágenes», y funcionan en Hyper-V, KVM y Proxmox VE. La primera vez, la aplicación la instala sola en unos minutos.

- **Entrar:** por el escritorio o por un terminal. En KVM, el escritorio necesita el visor de TigerVNC (`vncviewer`). En Proxmox VE se abre en la web del servidor, en la que tienes que haber entrado antes.
- **Evaluación:** el laboratorio dice hasta cuándo funciona. La de Windows 11 tiene que activarse por internet desde el primer día o se apaga cada hora. La aplicación no activa nada.

### Simulacros

Primero se crean todas las máquinas y se prepara cada tarea; el reloj empieza después, cuando tú digas. Cada ejercicio tiene su propio punto de partida, así que un error en uno no afecta a los demás, y puedes volver a uno anterior tal como lo dejaste. Al entregar, o al acabar el tiempo, las máquinas se congelan, ya no puedes entrar y se corrige. El resultado muestra solo lo que diga la certificación, que puede ser nada, como en el examen real. Mientras hay un simulacro abierto, no se pueden hacer los tests ni los ejercicios de esa certificación, que podrían dar las respuestas.

- **Tiempo:** en Windows, si el simulacro lo pide, se ve en una ventana pequeña por encima de las demás. Se detiene mientras la aplicación prepara las máquinas de una tarea, y entonces ni la tarea ni las máquinas están disponibles. Salvo que se pueda pausar, sigue aunque cierres la aplicación.
- **Internet:** si el simulacro lo pide, las máquinas se quedan sin internet. Si pide cortarlo en todo el equipo, solo se corta si lo activas y lo confirmas. Lo hace un proceso aparte, que necesita el permiso de administrador y solo sabe hacer eso. El sistema deshace el corte en cuanto ese proceso termina, también si la aplicación se cierra a la fuerza. En Linux ese proceso es `nft`, y el permiso lo pide `pkexec`; si falta alguno de los dos, o si las máquinas están en un servidor, solo se corta en las máquinas.

`platform --help` muestra las opciones, como usar otra carpeta.

Para probar tus certificaciones sin publicarlas, vincula la carpeta de tu catálogo: lo que guardas en ella se ve al momento. `platform --test <carpeta>` prueba todos sus ejercicios con su solución. La [guía del autor](https://github.com/0GMou/standard/blob/main/author-kit/guide.es.md) explica cómo escribirlas.

### Descarga directa o Microsoft Store

La descarga directa es la principal. La aplicación estará también en la Microsoft Store, para quien prefiera instalarla desde allí. Es el mismo programa, con el mismo código:

| | Descarga directa | Microsoft Store |
| --- | --- | --- |
| Actualizaciones | Instalando la versión nueva | Automáticas |
| Preparar Hyper-V | La aplicación, si quieres | A mano, con los pasos de arriba |
| Cortar internet en todo el equipo durante un simulacro | Sí | No, solo el de las máquinas: la Store no admite programas que pidan permiso de administrador |
| Carpeta de los datos | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Cada una tiene sus propios datos. Para pasar de una a otra, guarda una copia en **Ajustes** y recupérala en la otra.

## Repositorios

| Repositorio | Contenido |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | La aplicación |
| [standard](https://github.com/0GMou/standard) | El formato de las certificaciones, su validador, las pruebas de conformidad y el kit de autor |
| [certs](https://github.com/0GMou/certs) | El catálogo oficial |
| [mocks](https://github.com/0GMou/mocks) | Certificaciones ficticias para probar la aplicación |

La aplicación no sabe nada de ninguna certificación concreta. Todos los catálogos, también el oficial, se vinculan de la misma forma.

## Roadmap

| Versión | Alcance |
| --- | --- |
| 0.1 | Repositorios y primeras pruebas con Hyper-V |
| 0.2 | Estándar, validador, pruebas de conformidad y primer kit de autor |
| 0.3 | Aplicación base: catálogo, teoría, tests, progreso |
| 0.4 | Primer laboratorio: una máquina en Hyper-V, corregida por resultado final |
| 0.5 | Varias máquinas y redes, reparto de recursos |
| 0.6 | Simulacros |
| 0.7 | Linux: KVM y contenedores |
| 0.8 | Entornos remotos: Proxmox y nube |
| 0.9 | Kit de autor completo, revisión de seguridad, instaladores, documentación |
| 1.0 | Máquinas con Windows, equipos de red, imágenes propias, arranques que reparar, simulacros por partes |

## Compilar

Requiere Git, [Rust](https://www.rust-lang.org/tools/install) con rustup, que descarga la versión de `rust-toolchain.toml`, y un compilador de C. En Windows es el de las Build Tools de Visual Studio, que ofrece el instalador de Rust; en Debian y Ubuntu, `sudo apt install build-essential gcc-mingw-w64-x86-64`, donde lo segundo es para el programa que va dentro de las máquinas con Windows.

```sh
git clone https://github.com/0GMou/platform
cd platform
cargo run --release
```

La primera vez tarda unos minutos. El programa queda en `target/release/` y se puede abrir desde ahí. Para desarrollar basta `cargo run`, que compila más rápido.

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
| `web/locales/` | Un archivo por idioma. Añadir un archivo añade el idioma, y para la página que sale sin sesión se añade además en `web/js/app.js` |
| `brand/` | Nombre, logo, colores y tipografía. Cambiar la marca solo requiere esta carpeta |

`cargo test --workspace` necesita [mocks](https://github.com/0GMou/mocks) junto a este repositorio, y usa máquinas que solo existen en memoria. Estas otras solo se ejecutan si se piden:

| Prueba | Qué usa |
| --- | --- |
| `cargo test --test real -- --ignored --nocapture` | Máquinas reales, en Hyper-V o en KVM. Son las mismas pruebas en los dos |
| `cargo test --test containers -- --ignored --nocapture` | Contenedores reales, con Podman o Docker |
| `cargo test --test proxmox -- --ignored --nocapture --test-threads=1` | Un servidor Proxmox VE, con las variables que dice `../mocks/servers/proxmox/start.sh .`. Ese script crea uno en Docker |
| `CML=https://127.0.0.1:9443 cargo test --test cml -- --ignored --test-threads=1` | Algo que se comporta como Cisco Modeling Labs, con routers FRR reales. Lo enciende `sudo python3 ../mocks/servers/cml/server.py <carpeta> 9443`, en Linux |
| `cargo test --test cloud -- --ignored` | Algo que se comporta como AWS, sin máquinas. Lo enciende `../mocks/servers/cloud/start.sh`, y `MOTO` tiene su dirección |
| `cargo test --test aws -- --ignored --nocapture --test-threads=1` | Lo mismo con máquinas reales de QEMU. No demuestran que Amazon admita lo que se le pide |
| `cargo test --test oracle -- --ignored` | Algo que se comporta como Oracle Cloud, sin máquinas. Lo enciende el mismo script, y `ORACLE` tiene su dirección |
| `cargo test --test ampere -- --ignored --nocapture --test-threads=1 an_exercise the_life` | Lo mismo con máquinas reales de QEMU, que emula el procesador Arm y es lento. `../mocks/servers/cloud/oracle.py` dice cómo encenderlo |
| `cargo test --test cut -- --ignored` | Deja el equipo sin internet un momento. Necesita ser administrador en Windows, y `sudo` sin contraseña en Linux |

## Contribuir y seguridad

Consulta [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) y el [código de conducta](CODE_OF_CONDUCT.md). Se aplican a los cuatro repositorios.

## Licencia

[GNU AGPL 3.0](LICENSE). La tipografía de `brand/` tiene su propia [licencia](brand/typography-license.txt).

Los nombres de productos y marcas son de sus dueños, y solo dicen con qué funciona. Este proyecto no está afiliado a ninguno de ellos ni cuenta con su respaldo. Tener derecho a usar cada sistema, como Windows o las imágenes de Cisco, te corresponde a ti.
