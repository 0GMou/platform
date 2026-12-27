# Usar los laboratorios

[English](labs.md) · [Guía](README.es.md)

## Qué pasa cuando empiezas un ejercicio

<img src="images/guide/how-labs-work.svg" alt="Una pantalla, con un 1, unida por un cable a un grupo de tres máquinas con su propia red, con un 2. La aplicación, con un 3, llega a las máquinas por otro camino" width="100%">

1. **Tú entras desde tu terminal**, con la orden que te da la aplicación.
2. **Las máquinas están en su propia red.** Se crean para el ejercicio y se borran con el laboratorio.
3. **La aplicación las mira por otro camino**, sin usar esa red. Por eso puede corregir aunque la hayas dejado rota.

## Lo que tienes a mano

<img src="images/guide/lab.es.webp" alt="Tres partes de la página de un laboratorio, numeradas: las máquinas, los puntos de recuperación y las redes" width="100%">

1. **Máquinas.** Copia el acceso y pégalo en un terminal.
2. **Puntos de recuperación.** **Crear un punto** antes de probar algo delicado, y **Volver a este punto** si sale mal. Lo que hayas hecho después se pierde.
3. **Redes.** Qué máquina está en cada una y con qué dirección.

| Para | Elige | Qué pasa |
| --- | --- | --- |
| Seguir otro día | **Guardar y parar** | Deja de usar memoria y sigue donde estaba |
| Apagar como un ordenador | **Apagar** | Los discos se conservan |
| Volver al principio del ejercicio | **Empezar de nuevo** | Pierdes lo que hayas hecho en él |
| Liberar el disco | **Borrar el laboratorio** | Se borran sus máquinas, sus discos, sus puntos y sus redes. Tus resultados se conservan |

Al cerrar la aplicación, los laboratorios se guardan solos. En **Ajustes** puedes dejarlos encendidos.

## Prácticas que cambian

Algunas certificaciones sortean sus prácticas. Cada una encadena varios ejercicios, y el siguiente continúa en las mismas máquinas. Si te saltas uno que otro necesita, la aplicación lo deja resuelto.

- **Otra práctica** crea un laboratorio nuevo, con otros ejercicios y otros datos.
- **Repetir la práctica** vuelve a crear la misma.

## Cuando no cabe todo

Puede haber varios laboratorios encendidos a la vez. Cada máquina recibe hasta lo ideal que declara su certificación, y nunca menos que el mínimo. Si otro laboratorio necesita memoria, las demás ceden la que no usan.

Si aun así no cabe, la aplicación dice cuánta falta y te deja elegir qué laboratorio guardar. En **Ajustes**, **Memoria siempre libre** reserva una parte para tu equipo.

## Redes e internet

<img src="images/guide/how-networks-work.svg" alt="Dos laboratorios, con un 1 y un 2, y tu equipo, con un 3, separados entre sí" width="100%">

Un laboratorio (1) no ve a otro (2), ni a tu equipo o tu red (3). Así puedes tener dos con las mismas direcciones, salvo con Docker.

Si la certificación pide internet, sus máquinas salen sin ver nada más, salvo para pedirle a tu equipo su dirección y los nombres de internet. En Hyper-V lo hacen por la red `Default Switch`, y en KVM por la propia aplicación. No se crea ni cambia ninguna red NAT ni el cortafuegos.

## Casos especiales

**Solo tienes la consola.** Algunos ejercicios dejan una máquina que no arranca o a la que nadie puede entrar. Entonces la página te da la orden de su consola: lo que mostraría su pantalla desde que se enciende, con el menú de arranque. Si no aparece nada, pulsa Intro. Se sale con `Ctrl+]`. Hay consola en Hyper-V, KVM y Proxmox.

**Se comprueba qué programas usas.** Solo en algunos ejercicios, y avisándote antes. Las máquinas apuntan los que ejecutas, con todo lo que escribes detrás de su nombre. Ese registro no sale del laboratorio y se borra con él.

---

Siguiente: **[Hacer un simulacro](exams.es.md)**
