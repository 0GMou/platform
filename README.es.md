<div align="center">

<img src="brand/banner.svg" alt="" width="100%">

# Aprende con máquinas de verdad

Teoría, tests, laboratorios que se corrigen solos y simulacros de examen.<br>
En tu propio equipo, gratis y sin registrarte.

[![CI](https://img.shields.io/github/actions/workflow/status/0GMou/platform/ci.yml?branch=main&style=flat-square&label=pruebas&labelColor=181818)](https://github.com/0GMou/platform/actions/workflows/ci.yml?query=branch%3Amain)
[![Licencia](https://img.shields.io/github/license/0GMou/platform?style=flat-square&label=licencia&labelColor=181818&color=d1121c)](LICENSE)
![Sistemas](https://img.shields.io/badge/para-Windows_y_Linux-484848?style=flat-square&labelColor=181818)

[English](README.md) · **Español**

[Empezar](#empezar) · [Laboratorios](docs/labs.es.md) · [Simulacros](docs/exams.es.md) · [Crear contenido](#crea-tu-propio-contenido) · [Desarrollo](docs/development.es.md)

</div>

![Un ejercicio ya corregido: el enunciado, los objetivos conseguidos y las dos máquinas del laboratorio](docs/images/exercise.es.webp)

> [!NOTE]
> Todavía no hay ninguna versión publicada: la primera será la 1.0. Hasta entonces hay que [compilarla](#empezar), y el catálogo oficial está vacío.

## Qué hace

- **Laboratorios reales.** Crea las máquinas y las redes que pide cada ejercicio, y tú entras desde tu propio terminal.
- **Corrección automática.** Mira cómo han quedado las máquinas y te dice qué objetivos has conseguido. Si el ejercicio lo pide, las reinicia antes, para comprobar que lo que has hecho perdura.
- **Práctica que no se memoriza.** Los nombres, direcciones y puertos pueden cambiar en cada intento, y siempre puedes repetir uno con los mismos datos.
- **Equivocarse sale gratis.** Guarda un punto de recuperación y vuelve a él si algo sale mal.
- **Simulacros como el examen.** Con su reloj, sin internet si el examen es así, y con las máquinas congeladas al entregar.
- **Tus datos son tuyos.** Tu progreso no sale de tu equipo, y la aplicación [no recoge nada sobre ti](PRIVACY.es.md).
- **Abierto.** Cada certificación, que es un curso completo, está escrita en archivos de texto. Cualquiera puede crear y compartir las suyas.

| Tus laboratorios | Tus simulacros |
| --- | --- |
| ![Un laboratorio encendido, con sus dos máquinas, su red y sus puntos de recuperación](docs/images/lab.es.webp) | ![Un simulacro en marcha, con el tiempo que queda y una tarea](docs/images/exam.es.webp) |

<sub>Las capturas son de una certificación ficticia de <a href="https://github.com/0GMou/mocks">mocks</a>, con máquinas reales en Hyper-V.</sub>

## Dónde se hacen los laboratorios

Primero en tu equipo. Si no puede, en tu servidor, y en la nube solo si nada más sirve. Puedes elegir otro orden.

| Entorno | Qué necesitas | Con qué se ha probado |
| --- | --- | --- |
| **Hyper-V** | Windows, salvo la edición Home | Máquinas reales |
| **KVM** | Linux de 64 bits (x86-64) | Máquinas reales |
| **Podman o Docker** | Windows o Linux | Contenedores reales, en Linux |
| **Proxmox VE** | Tu servidor | Un servidor de pruebas, todavía no uno físico |
| **Cisco Modeling Labs** | El tuyo, o el que instala la aplicación | La edición gratuita, en Hyper-V |
| **Oracle Cloud** | Una cuenta. Solo usa lo gratuito | Una cuenta real |
| **AWS** | Una cuenta. Amazon te cobra lo que uses | Una cuenta real, antes de cambiar los permisos que pide |

Los requisitos exactos, los costes y los límites de cada uno están en [Laboratorios](docs/labs.es.md).

## Empezar

1. Instala lo que hace falta para compilar: [Git](https://git-scm.com/downloads), [Rust](https://www.rust-lang.org/tools/install) y un compilador de C.
   - **Windows:** las Build Tools de Visual Studio, que ofrece el instalador de Rust.
   - **Debian y Ubuntu:** `sudo apt install build-essential gcc-mingw-w64-x86-64`
2. Descárgala y ábrela. La primera vez tarda unos minutos, y después aparece en tu navegador:

   ```sh
   git clone https://github.com/0GMou/platform
   cd platform
   cargo run --release
   ```

3. En **Catálogo**, elige **Vincular un catálogo** y escribe `https://github.com/0GMou/mocks`. Son certificaciones ficticias, pero sirven para probarlo todo.
4. Instala una y empieza. «Cartografía de Lumen» no necesita laboratorios. En las demás, la aplicación te dice si a tu equipo le falta algo.

Dónde guarda tus datos y cómo se desinstala está en [Instalar](docs/install.es.md). Si Windows no abre el programa, [este es el motivo](docs/install.es.md).

## Crea tu propio contenido

No hace falta programar: describes el laboratorio, el ejercicio y qué hay que comprobar, y la aplicación hace el resto. Al vincular la carpeta en la que escribes, lo que guardas se ve al momento.

```toml
title = "Create a user"
statement = "Create the user `{{var.user}}`, with a home folder."

[[objectives]]
id = "exists"
title = "The user {{var.user}} exists"
checks = [{ kind = "user", name = "{{var.user}}" }]
```

La [guía del autor](https://github.com/0GMou/standard/blob/main/author-kit/guide.es.md) lo explica paso a paso, también para hacerlo con una IA. `platform --test <carpeta>` prueba todos los ejercicios de un catálogo con su solución.

## Cómo encaja todo

```mermaid
flowchart LR
    standard["<b>standard</b><br>El formato"]
    subgraph catalogs [Catálogos]
        certs["<b>certs</b><br>El oficial"]
        mocks["<b>mocks</b><br>El de pruebas"]
        yours["El tuyo, o el<br>de cualquiera"]
    end
    platform["<b>platform</b><br>La aplicación"]
    labs["Laboratorios<br>en tu equipo, en tu<br>servidor o en la nube"]
    standard -.->|define| catalogs
    catalogs -->|se vinculan a| platform
    platform -->|crea y corrige| labs
```

| Repositorio | Contenido |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | La aplicación |
| [standard](https://github.com/0GMou/standard) | El formato de las certificaciones, su validador, las pruebas de conformidad y el kit de autor |
| [certs](https://github.com/0GMou/certs) | El catálogo oficial |
| [mocks](https://github.com/0GMou/mocks) | Certificaciones ficticias para probar la aplicación |

La aplicación no sabe nada de ninguna certificación concreta. Todos los catálogos, también el oficial, se vinculan de la misma forma.

## Documentación

| Para | Lee |
| --- | --- |
| Saber qué necesita, qué cuesta y qué límites tiene cada entorno | [Laboratorios](docs/labs.es.md) |
| Saber cómo funcionan el reloj, el corte de internet y la entrega | [Simulacros](docs/exams.es.md) |
| Instalarla, encontrar tus datos o quitarla sin dejar restos | [Instalar](docs/install.es.md) |
| Saber con quién se conecta y qué envía | [Privacidad](PRIVACY.es.md) |
| Compilarla, probarla y saber qué hay en cada carpeta | [Desarrollo](docs/development.es.md) |
| Ver qué ha cambiado | [Cambios](CHANGELOG.es.md) |

## Contribuir y seguridad

Las incidencias y las propuestas de cambio son bienvenidas, en español o en inglés. Consulta [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) y el [código de conducta](CODE_OF_CONDUCT.md). Se aplican a los cuatro repositorios.

## Licencia

[GNU AGPL 3.0](LICENSE). La tipografía de `brand/` tiene su propia [licencia](brand/typography-license.txt).

Los nombres de productos y marcas son de sus dueños, y solo dicen con qué funciona. Este proyecto no está afiliado a ninguno de ellos ni cuenta con su respaldo. Tener derecho a usar cada sistema, como Windows o las imágenes de Cisco, te corresponde a ti.
