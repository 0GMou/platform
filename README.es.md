# Plataforma

[English](README.md)

Plataforma local de aprendizaje práctico, para un solo usuario. Lee certificaciones (cursos completos descritos en archivos de texto), prepara laboratorios reales en tu propio equipo y corrige el resultado automáticamente.

**Estado:** desarrollo inicial (0.1). Todavía no hay nada que instalar ni usar.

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
cargo build
```

## Contribuir y seguridad

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) y [SECURITY.md](SECURITY.md). Se aplican a los cuatro repositorios.

## Licencia

[GNU AGPL 3.0](LICENSE).
