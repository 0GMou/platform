# Plataforma

[English](README.md)

Plataforma local de aprendizaje práctico, para un solo usuario. Lee certificaciones (cursos completos descritos en archivos de texto), prepara laboratorios reales en tu propio equipo y corrige el resultado automáticamente.

**Estado:** desarrollo inicial (0.3). Ya instala certificaciones y tiene teoría, tests, progreso y copias de seguridad, en español e inglés. Los laboratorios llegan en la 0.4 y los simulacros en la 0.6; hasta entonces, solo los enumera.

## Usar

1. Descarga el programa de la [página de versiones](https://github.com/0GMou/platform/releases) y ábrelo. La aplicación aparece en el navegador y se cierra con su última pestaña.
2. En **Catálogo**, vincula un repositorio de certificaciones e instala una. Después funciona sin internet.

**Si Windows no abre el programa.** Todavía no está firmado, así que al descargarlo aparece el aviso «Windows protegió su PC». Si lo has descargado de la página de versiones de este repositorio, pulsa **Más información** y después **Ejecutar de todas formas**. Para comprobar antes que el archivo es el original, compara el resultado de `Get-FileHash platform-windows-x86-64.zip` en PowerShell con el de `SHA256SUMS`, en la misma página. Si el equipo tiene activado el Control inteligente de aplicaciones de Windows 11, puede bloquearlo sin ofrecer esa opción.

| Sistema | Carpeta de los datos |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

`platform --help` muestra las opciones, como usar otra carpeta.

Para probar tus certificaciones sin publicarlas, vincula la carpeta de tu catálogo. La [guía del autor](https://github.com/0GMou/standard/blob/main/author-kit/guide.es.md) explica cómo escribirlas.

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
| 0.9 | Kit de autor completo, revisión de seguridad, instalador firmado, documentación |

## Compilar

Requiere una versión estable de [Rust](https://www.rust-lang.org/tools/install).

```sh
cargo run
```

| Carpeta | Contenido |
| --- | --- |
| `src/engine/` | Valores de las variables y corrección |
| `src/catalog/` | Catálogos vinculados |
| `src/store/` | Datos del alumno |
| `src/http/` | Servidor local de la interfaz |
| `web/` | Interfaz. Cada archivo de `web/js/modules/` es una parte que solo aparece cuando una certificación la usa |
| `web/locales/` | Un archivo por idioma. Añadir un archivo añade el idioma |
| `brand/` | Nombre, logo, colores y tipografía. Cambiar la marca solo requiere esta carpeta |

## Contribuir y seguridad

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) y [SECURITY.md](SECURITY.md). Se aplican a los cuatro repositorios.

## Licencia

[GNU AGPL 3.0](LICENSE). La tipografía de `brand/` tiene su propia [licencia](brand/typography-license.txt).
