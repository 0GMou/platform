<div align="center">

<img src="brand/banner.svg" alt="" width="100%">

# Aprende con máquinas de verdad

Teoría, tests, laboratorios que se corrigen solos y simulacros de examen.<br>
En tu propio equipo, con Windows o Linux, gratis y sin registrarte.

**[Descargar](https://github.com/0GMou/platform/releases/latest)** · [Empezar](#empezar) · [Crear contenido](#crea-tu-propio-contenido) · [Documentación](#documentación) · [English](README.md)

</div>

<br>

<img src="docs/images/exercise.es.webp" alt="Un ejercicio ya corregido: el enunciado, los objetivos conseguidos, la nota y las dos máquinas del laboratorio" width="100%">

## Practica, y sabe si lo has hecho bien

Cada ejercicio crea sus propias máquinas y tú entras desde tu terminal. Al corregir, la aplicación mira cómo han quedado y te dice qué objetivos has conseguido. Los nombres, las direcciones y los puertos pueden cambiar en cada intento, y también los ejercicios de cada práctica y de cada simulacro, así que no sirve memorizar.

## Equivócate sin miedo

Guarda un punto de recuperación antes de probar algo y vuelve a él si sale mal. Cada laboratorio tiene sus redes, separadas de las demás, y al borrarlo desaparecen sus máquinas y sus discos.

<img src="docs/images/lab.es.webp" alt="Las máquinas de un laboratorio, sus puntos de recuperación y su red" width="100%">

## Llega al examen habiéndolo hecho ya

Un simulacro tiene su reloj, sus tareas y su material permitido. Si el examen es sin internet, el simulacro también. Al entregar, las máquinas se congelan y se corrige.

<img src="docs/images/exam.es.webp" alt="Un simulacro en marcha: la tarea, sus objetivos, el tiempo que queda y las máquinas" width="100%">

## Todo queda en tus manos

- **Tus datos son tuyos.** Tu progreso no sale de tu equipo, y la aplicación [no recoge nada sobre ti](PRIVACY.es.md).
- **El contenido es abierto.** Cada certificación es un curso completo escrito en archivos de texto, con un [estándar](https://github.com/0GMou/standard/blob/main/README.es.md) que cualquiera puede usar.
- **El código también.** Puedes leerlo, cambiarlo y compartirlo.

## Dónde se hacen los laboratorios

Primero en tu equipo. Si no puede, en tu servidor, y en la nube solo si nada más sirve. Puedes elegir otro orden.

| Dónde | Con qué | Qué necesitas |
| --- | --- | --- |
| **Tu equipo** | Hyper-V | Windows, salvo la edición Home |
| | KVM | Linux de 64 bits (x86-64) |
| | Podman o Docker | Windows o Linux |
| **Tu servidor** | Proxmox VE | Un servidor con él |
| | Cisco Modeling Labs | El tuyo, o el que la aplicación instala en tu equipo |
| **La nube** | Oracle Cloud | Una cuenta. Solo usa lo gratuito |
| | AWS, experimental | Una cuenta. Amazon te cobra lo que uses |

Los requisitos exactos, los costes, los límites y hasta dónde se ha probado cada uno están en [Laboratorios](docs/labs.es.md).

## Empezar

1. Descarga la [última versión](https://github.com/0GMou/platform/releases/latest) e instálala.
   - **Windows:** abre `platform-windows-x86-64.msi`.
   - **Linux:** descomprime `platform-linux-x86-64.tar.gz` y ejecuta su `install.sh`.
2. Ábrela. Aparece en tu navegador.
3. En **Catálogo**, instala una certificación. Para añadir las de otra persona, o las tuyas, elige **Vincular un catálogo** y escribe su dirección o su carpeta.
4. Empieza por la teoría, un test o un ejercicio. Si a tu equipo le falta algo para un laboratorio, la aplicación te lo dice.

Si Windows no abre el programa, o quieres saber dónde están tus datos, consulta [Instalar](docs/install.es.md).

## Crea tu propio contenido

No hace falta programar: describes el laboratorio, el ejercicio y qué hay que comprobar, y la aplicación hace el resto. Al vincular la carpeta en la que escribes, lo que guardas se ve al momento.

```toml
title = "Crear un usuario"
statement = "Crea el usuario `{{var.user}}`, con carpeta personal."

[[objectives]]
id = "exists"
title = "El usuario {{var.user}} existe"
checks = [{ kind = "user", name = "{{var.user}}" }]
```

La [guía del autor](https://github.com/0GMou/standard/blob/main/author-kit/guide.es.md) lo explica paso a paso, también para hacerlo con una IA.

## La plataforma y el estándar

La aplicación no sabe nada de ninguna certificación concreta. Lee cualquier catálogo que siga el estándar, y todos se vinculan de la misma forma.

| Repositorio | Contenido |
| --- | --- |
| [platform](https://github.com/0GMou/platform) | La aplicación |
| [standard](https://github.com/0GMou/standard/blob/main/README.es.md) | El formato de las certificaciones, su validador y la guía del autor |
| [certs](https://github.com/0GMou/certs/blob/main/README.es.md) | El catálogo de [0GMou](https://github.com/0GMou). Cualquiera puede publicar el suyo |

## Documentación

| Para | Lee |
| --- | --- |
| Saber qué necesita, qué cuesta y qué límites tiene cada entorno | [Laboratorios](docs/labs.es.md) |
| Saber cómo funcionan el reloj, el corte de internet y la entrega | [Simulacros](docs/exams.es.md) |
| Instalarla, encontrar tus datos o quitarla sin dejar restos | [Instalar](docs/install.es.md) |
| Saber con quién se conecta y qué envía | [Privacidad](PRIVACY.es.md) |
| Ver qué ha cambiado | [Cambios](CHANGELOG.es.md) |

## Contribuir y seguridad

Las incidencias y las propuestas de cambio son bienvenidas, en español o en inglés. Antes de proponer un cambio, lee las [normas de contribución](CONTRIBUTING.md) y el [código de conducta](CODE_OF_CONDUCT.md). Los fallos de seguridad se comunican [en privado](SECURITY.md). Quien contribuye cede los derechos sobre lo que aporta, con [un acuerdo](AGREEMENT.es.md) que se firma en la propia pull request.

## Licencia

[GNU AGPL 3.0](LICENSE). La tipografía de `brand/` tiene su propia [licencia](brand/typography-license.txt).

Los nombres de productos y marcas son de sus dueños, y solo dicen con qué funciona. Este proyecto no está afiliado a ninguno de ellos ni cuenta con su respaldo. Tener derecho a usar cada sistema, como Windows o las imágenes de Cisco, te corresponde a ti.
